//! What the checker needs to know about places: their types with regions, whether two of
//! them overlap, and what to call them in a message.

use {
    crate::{
        ErrorLevel, Result,
        borrow_check::{
            adt::Adts,
            lenient,
            regions::{RegionVids, erase},
        },
        execution::{Body, Place, Projection, field_type_at},
        type_::{RegionVid, Type},
        type_check::LocalId,
    },
    indexmap::IndexMap,
    std::mem,
};

/// The types of the places of a body, with the regions the checker gave them.
pub struct PlaceTypes<'a> {
    /// The type of every local, renumbered.
    pub locals: IndexMap<LocalId, Type>,
    pub adts: Adts<'a>,
    pub vids: RegionVids,
    /// The number of the `'static` region.
    pub static_region: RegionVid,
}

impl PlaceTypes<'_> {
    /// The type of what lives at `place`. `None` if nothing static says: a field of an enum
    /// depends on the variant, and a body with generic parameters may name a type that is
    /// not resolved far enough.
    pub fn of_place(&self, place: &Place) -> Result<Option<Type>> {
        self.of_prefix(place, place.projections.len())
    }

    /// The type of `place` cut after its first `length` projections.
    pub fn of_prefix(&self, place: &Place, length: usize) -> Result<Option<Type>> {
        let Some(mut type_) = self.locals.get(&place.local).cloned() else {
            lenient("a local that has no type")?;
            return Ok(None);
        };
        for projection in &place.projections[..length] {
            let Some(projected) = self.project(&type_, projection)? else {
                let part = match projection {
                    Projection::Field { .. } => "a field",
                    Projection::Deref | Projection::BoxDeref => "what is behind",
                    Projection::Index(_) => "an element",
                };
                lenient(format_args!("{part} of a place of type `{type_}`"))?;
                return Ok(None);
            };
            type_ = projected;
        }
        Ok(Some(type_))
    }

    /// The type of a field of a struct, a union or a variant of an enum, of type `type_`.
    pub fn field(&self, type_: &Type, variant: usize, index: usize) -> Result<Option<Type>> {
        self.adts
            .field_type(&self.vids, self.static_region, type_, variant, index)
    }

    /// The type of the part of a value of type `type_` that `projection` leads to. `None`
    /// if nothing says, which whoever asks leaves out.
    fn project(&self, type_: &Type, projection: &Projection) -> Result<Option<Type>> {
        Ok(match projection {
            Projection::Field { index, .. } => match type_ {
                Type::Tuple(tuple) => tuple.fields().get(*index).cloned(),
                Type::Array(array) => Some(array.item().clone()),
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
                _ => None,
            },
            Projection::Deref => type_.pointee().cloned(),
            Projection::BoxDeref => type_.box_target().cloned(),
            Projection::Index(_) => None,
        })
    }
}

/// How far into a place an access reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    /// The place itself, and not what its references and boxes lead to: an assignment
    /// replaces a reference without touching what it pointed at.
    Shallow,
    /// The place and everything reachable from it.
    Deep,
}

/// Whether an access to `accessed` touches what a borrow of `borrowed` covers.
///
/// A tracked borrow never goes through a shared reference or a raw pointer, so a `Deref` in
/// `borrowed` is always of a `&mut`.
pub fn places_conflict(borrowed: &Place, accessed: &Place, depth: Depth) -> Result<bool> {
    if borrowed.local != accessed.local {
        return Ok(false);
    }
    let mut borrowed_projections = borrowed.projections.iter();
    for accessed_projection in &accessed.projections {
        let Some(borrowed_projection) = borrowed_projections.next() else {
            // The access is to a part of what is borrowed.
            return Ok(true);
        };
        // Different fields are disjoint. So are two projections that should not be seen at
        // the same position at all.
        if borrowed_projection != accessed_projection {
            if mem::discriminant(borrowed_projection) != mem::discriminant(accessed_projection) {
                lenient("two places that go on from the same place in different ways")?;
            }
            return Ok(false);
        }
    }
    // What is borrowed is the accessed place or a part of it. A shallow access stops at a
    // reference or a box, so it does not reach a part behind one.
    Ok(match depth {
        Depth::Deep => true,
        Depth::Shallow => !borrowed_projections
            .any(|projection| matches!(projection, Projection::Deref | Projection::BoxDeref)),
    })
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
