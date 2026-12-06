//! What the checker needs to know about places: their types with regions, whether two of
//! them overlap, and what to call them in a message.

use {
    crate::{
        ErrorLevel, Result, ScopePath, bail,
        borrow_check::{
            adt::Adts,
            drop::DropImpls,
            lenient,
            regions::{RegionVids, erase},
        },
        definitions::Knowns,
        execution::{Body, Place, Projection, field_type_at},
        type_::{Region, RegionVid, Type},
        type_check::LocalId,
    },
    indexmap::IndexMap,
    std::{cell::RefCell, collections::HashMap},
};

/// The types of the places of a body, with the regions the checker gave them.
pub struct PlaceTypes<'a> {
    /// The type of every local, renumbered.
    pub locals: IndexMap<LocalId, Type>,
    pub adts: Adts<'a>,
    pub vids: RegionVids,
    /// The number of the `'static` region.
    pub static_region: RegionVid,
    pub drop_impls: DropImpls,
    /// Where the body is declared.
    pub scope_path: &'a ScopePath,
    /// The bounds the body is checked under.
    pub knowns: &'a Knowns,
    /// The region of each lifetime the body cannot choose: `'static`, and those declared
    /// around the body that were met so far. A type written in the body or in a bound can
    /// name one that the signature does not, so this grows as the body is gone through.
    pub universal: RefCell<HashMap<Region, RegionVid>>,
}

/// A place, and the type of what is there after each number of its projections.
///
/// A place alone does not say them all: the type of a field of an enum takes knowing the
/// variant, which only the pattern that led there does.
#[derive(Clone)]
pub struct TypedPlace {
    pub place: Place,
    /// One more than there are projections: the type of the local, then the type after each
    /// projection. `None` where nothing says, which was reported where it was found.
    types: Vec<Option<Type>>,
}

impl TypedPlace {
    /// The type of what lives at the place.
    pub fn type_(&self) -> Option<&Type> {
        self.types.last().and_then(Option::as_ref)
    }

    /// The type of what the projection at `index` goes into.
    pub fn parent(&self, index: usize) -> Option<&Type> {
        self.types.get(index).and_then(Option::as_ref)
    }

    /// The part of the place that `projection` leads to, which is of type `type_`.
    pub fn project(mut self, projection: Projection, type_: Option<Type>) -> Self {
        self.place = self.place.project(projection);
        self.types.push(type_);
        self
    }
}

/// What a projection of a borrowed place goes into, as far as it changes what the borrow
/// covers.
#[derive(Debug, Clone, Copy, Default)]
pub struct Parent {
    /// The fields of a union share their memory.
    pub is_union: bool,
    /// The type has a `Drop` implementation, which can reach everything in the value.
    pub has_drop_code: bool,
}

impl PlaceTypes<'_> {
    /// The type of what lives at `place`. `None` if nothing says, which is reported here: a
    /// body with generic parameters may name a type that is not resolved far enough.
    pub fn of_place(&self, place: &Place) -> Result<Option<Type>> {
        Ok(self.typed(place)?.types.pop().flatten())
    }

    /// `place` with the types along it.
    pub fn typed(&self, place: &Place) -> Result<TypedPlace> {
        let Some(local) = self.locals.get(&place.local) else {
            bail!(
                ErrorLevel::Detailed,
                "borrow check met a local that the body does not declare"
            );
        };
        let mut types = Vec::with_capacity(place.projections.len() + 1);
        let mut type_ = Some(local.clone());
        for projection in &place.projections {
            let projected = match &type_ {
                Some(type_) => {
                    let projected = self.project(type_, projection)?;
                    if projected.is_none() {
                        let part = match projection {
                            Projection::Field { .. } => "a field",
                            Projection::Deref | Projection::BoxDeref => "what is behind",
                            Projection::Index(_) => "an element",
                        };
                        lenient(format_args!("{part} of a place of type `{type_}`"))?;
                    }
                    projected
                }
                None => None,
            };
            types.push(type_);
            type_ = projected;
        }
        types.push(type_);
        Ok(TypedPlace {
            place: place.clone(),
            types,
        })
    }

    /// The type of a field of a struct, a union or a variant of an enum, of type `type_`.
    pub fn field(&self, type_: &Type, variant: usize, index: usize) -> Result<Option<Type>> {
        let field = self
            .adts
            .field_type(&self.vids, self.static_region, type_, variant, index)?;
        field.map(|field| self.normalize(&field)).transpose()
    }

    /// The type of the part of a value of type `type_` that `projection` leads to. `None`
    /// if nothing says, which whoever asks reports.
    fn project(&self, type_: &Type, projection: &Projection) -> Result<Option<Type>> {
        Ok(match projection {
            Projection::Field { index, .. } => match type_ {
                Type::Tuple(tuple) => tuple.fields().get(*index).cloned(),
                Type::Array(array) => Some(array.item().clone()),
                Type::Slice(slice) => Some(slice.item().clone()),
                Type::Struct(_) | Type::Union(_) => match self.field(type_, 0, *index)? {
                    Some(field) => Some(field),
                    // The declaration does not say it outright. The shape of the type is
                    // still worth having, without regions: whether a place is behind a
                    // shared reference decides if a borrow of it is tracked at all.
                    None => {
                        let definitions = self.adts.definitions();
                        let field =
                            field_type_at(&erase(type_), *index, definitions, ErrorLevel::Minimal);
                        return Ok(field.ok().map(|field| erase(&field)));
                    }
                },
                // Which variant the field is of is what a pattern says, and a pattern
                // follows the types on its own.
                Type::Enum(_) => bail!(
                    ErrorLevel::Detailed,
                    "borrow check met a field of an enum outside of a pattern"
                ),
                _ => None,
            },
            Projection::Deref => type_.pointee().cloned(),
            Projection::BoxDeref => type_.box_target().cloned(),
            Projection::Index(_) => bail!(
                ErrorLevel::Detailed,
                "borrow check met a place that indexes, which lowering does not make"
            ),
        })
    }
}

/// How far into a place an access reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    /// The place itself, and not what its references and boxes lead to: the storage of a
    /// reference goes away without touching what it pointed at.
    Shallow,
    /// The place and everything that is dropped with it: what its boxes own, but not what
    /// its references lead to. A type with a `Drop` implementation is the exception, since
    /// that code can follow the references too.
    Drop,
    /// The place and everything reachable from it.
    Deep,
}

/// Whether an access to `accessed` touches what a borrow of `borrowed` covers. `parents`
/// says what each projection of `borrowed` goes into.
///
/// A tracked borrow never goes through a shared reference or a raw pointer, so a `Deref` in
/// `borrowed` is always of a `&mut`.
pub fn places_conflict(
    borrowed: &Place,
    parents: &[Parent],
    accessed: &Place,
    depth: Depth,
) -> Result<bool> {
    if borrowed.local != accessed.local {
        return Ok(false);
    }
    for (index, accessed_projection) in accessed.projections.iter().enumerate() {
        let Some(borrowed_projection) = borrowed.projections.get(index) else {
            // The access is to a part of what is borrowed.
            return Ok(true);
        };
        if borrowed_projection == accessed_projection {
            continue;
        }
        match (borrowed_projection, accessed_projection) {
            // Different fields are disjoint, unless they are the fields of a union.
            (Projection::Field { .. }, Projection::Field { .. }) => {
                return Ok(parents.get(index).is_some_and(|parent| parent.is_union));
            }
            _ => bail!(
                ErrorLevel::Detailed,
                "borrow check met two places that go on from the same place in different ways"
            ),
        }
    }
    // What is borrowed is the accessed place or a part of it.
    let rest = accessed.projections.len()..borrowed.projections.len();
    match depth {
        Depth::Deep => Ok(true),
        Depth::Shallow => Ok(!borrowed.projections[rest]
            .iter()
            .any(|projection| matches!(projection, Projection::Deref | Projection::BoxDeref))),
        Depth::Drop => {
            for index in rest {
                match &borrowed.projections[index] {
                    Projection::Deref => return Ok(false),
                    Projection::Field { .. } => {
                        if parents
                            .get(index)
                            .is_some_and(|parent| parent.has_drop_code)
                        {
                            return Ok(true);
                        }
                    }
                    Projection::BoxDeref | Projection::Index(_) => {}
                }
            }
            Ok(true)
        }
    }
}

/// The place as the source would write it, for a message. `None` for a place the source has
/// no name for.
pub fn describe(place: &Place, body: &Body) -> Option<String> {
    if body.is_generated(&place.local) {
        return None;
    }
    let mut output = place.local.ident().to_string();
    let mut projections = place.projections.iter().peekable();
    while let Some(projection) = projections.next() {
        match projection {
            Projection::Field { index, name } => match name {
                Some(name) => output.push_str(&format!(".{name}")),
                None => output.push_str(&format!(".{index}")),
            },
            Projection::Deref | Projection::BoxDeref => {
                // A field is reached through a reference without writing the dereference.
                if !matches!(projections.peek(), Some(Projection::Field { .. })) {
                    output = format!("*{output}");
                }
            }
            Projection::Index(_) => return None,
        }
    }
    Some(output)
}
