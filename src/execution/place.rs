//! Where a value lives.

use {
    crate::{
        Result, bail,
        definitions::{Knowns, SubstitutionContext},
        error::{Context, ErrorLevel, WithErrSpan},
        execution::MemoryRef,
        layout::MemoryLayoutKind,
        packages::Definitions,
        type_::{Type, load_pointee},
        type_check::LocalId,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::{
        fmt::{Display, Write},
        hash::{Hash, Hasher},
        mem::discriminant,
    },
    syn::Ident,
};

/// A local, optionally narrowed by projections (e.g. field accessors, deref).
///
/// For every executble expression or block, a known output `Place` is provided.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Place {
    pub local: LocalId,
    pub projections: Vec<Projection>,
}

impl Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut string = format!("{}", self.local.ident());
        for projection in &self.projections {
            match projection {
                Projection::Field { index, name } => {
                    if let Some(name) = name {
                        write!(string, ".{name}")?;
                    } else {
                        write!(string, ".{index}")?;
                    }
                }
                Projection::Deref | Projection::BoxDeref => string = format!("*{string}"),
                Projection::Index(place) => write!(string, "[{place}]")?,
            }
        }

        write!(f, "{string}")
    }
}

impl Place {
    /// Create a place corresponding to the specified local binding.
    pub fn local(local: LocalId) -> Self {
        Self {
            local,
            projections: Vec::new(),
        }
    }

    /// Apply a projection (e.g. field accessors, deref) to the place.
    pub fn project(mut self, projection: Projection) -> Self {
        self.projections.push(projection);
        self
    }

    /// The part of this place that an initialization flag can describe.
    ///
    /// Only the leading run of field and box projections qualifies. A `Deref` ends it:
    /// reading or writing through `*r` says nothing about
    /// whether the local holding `r` is initialized.
    /// That is also what keeps `self.0` inside a `Drop::drop` body -- which
    /// is `(*self).0` -- out of the flag table. A box owns what it points at, so
    /// `*b` can be moved out of like a field can.
    pub fn flag_path(&self) -> Self {
        let fields = self
            .projections
            .iter()
            .take_while(|projection| projection.is_init_flag_path())
            .cloned()
            .collect();
        Self {
            local: self.local.clone(),
            projections: fields,
        }
    }

    /// Whether this place is entirely described by an initialization flag.
    pub fn is_init_flag_path(&self) -> bool {
        self.projections
            .iter()
            .all(|projection| projection.is_init_flag_path())
    }

    /// This place with its last projection removed, or `None` for a bare local.
    pub fn parent(&self) -> Option<Self> {
        let mut projections = self.projections.clone();
        projections.pop()?;
        Some(Self {
            local: self.local.clone(),
            projections,
        })
    }
}

/// A transformation of a place.
///
/// A field's `name` is display-only and deliberately stays out of `PartialEq`/`Hash`: the same
/// field is named by lowering (from the source) and by the drop walk (from the field definition),
/// and a place is a key into [`DropFlags`](crate::execution::DropFlags). Comparing the name would
/// turn a cosmetic difference into a missed flag.
#[derive(Debug, Clone)]
pub enum Projection {
    /// Access to a field of a struct, struct-like variant or tuple,
    /// or access to an array element.
    Field {
        index: usize,
        /// Only for display purposes.
        name: Option<Ident>,
    },
    /// Derefernce of a reference or pointer.
    Deref,
    /// Dereference of a `Box`: the value it owns, behind the pointer it holds.
    BoxDeref,
    // TODO: use for slice indexing or remove
    // TODO: impl slices
    #[allow(dead_code)]
    Index(Place),
}

impl PartialEq for Projection {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Projection::Field { index, .. }, Projection::Field { index: other, .. }) => {
                index == other
            }
            (Projection::Deref, Projection::Deref) => true,
            (Projection::BoxDeref, Projection::BoxDeref) => true,
            (Projection::Index(place), Projection::Index(other)) => place == other,
            _ => false,
        }
    }
}

impl Eq for Projection {}

impl Hash for Projection {
    fn hash<H: Hasher>(&self, state: &mut H) {
        discriminant(self).hash(state);
        match self {
            Projection::Field { index, .. } => index.hash(state),
            Projection::Deref | Projection::BoxDeref => {}
            Projection::Index(place) => place.hash(state),
        }
    }
}

impl Projection {
    pub fn unnamed_field(index: usize) -> Self {
        Self::Field { index, name: None }
    }

    pub fn named_field(index: usize, name: Ident) -> Self {
        Self::Field {
            index,
            name: Some(name),
        }
    }

    /// Whether a place ending in this projection can have an initialization flag of its own:
    /// a field, or the content of a box.
    #[must_use]
    pub fn is_init_flag_path(&self) -> bool {
        matches!(self, Self::Field { .. } | Self::BoxDeref)
    }
}

impl Place {
    /// Visit this place and any place nested in an index projection.
    pub fn try_for_each_place(&self, f: &mut impl FnMut(&Place) -> Result<()>) -> Result<()> {
        f(self)?;
        for projection in &self.projections {
            if let Projection::Index(index) = projection {
                index.try_for_each_place(f)?;
            }
        }
        Ok(())
    }
}

/// A place being read, and the source it was read from.
///
/// The span is what the analysed representation carried on every node. Only reads need one:
/// an assignment's destination is described by its own statement, but "argument 2 of this
/// call" has no other way to say where it came from, and an error about it should point at
/// the argument rather than the whole call.
#[derive(Debug, Clone)]
pub struct Operand {
    pub place: Place,
    pub span: Span,
    pub type_: Type,
    pub is_copy: bool,
}

impl Operand {
    pub fn new(place: Place, span: Span, type_: Type, context: Definitions<'_>) -> Self {
        // During execution, type should be concrete - no `Knowns` needed.
        // Outside of execution, `is_copy` field is unused.
        Self {
            is_copy: context.is_copy(&type_, &Knowns::EMPTY),
            place,
            span,
            type_,
        }
    }

    #[cfg(test)]
    pub fn new_for_test(place: Place, span: Span, type_: Type, is_copy: bool) -> Self {
        Self {
            place,
            span,
            type_,
            is_copy,
        }
    }

    pub fn try_for_each_place(&self, f: &mut impl FnMut(&Place) -> Result<()>) -> Result<()> {
        self.place.try_for_each_place(f)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let type_ = self.type_.substitute_params(context)?;

        Ok(Self {
            is_copy: context.definitions.is_copy(&type_, &Knowns::EMPTY),
            place: self.place.clone(),
            span: self.span.clone(),
            type_,
        })
    }
}

/// The offset, size and type of the field at `index`, for a struct, tuple or array.
pub(super) fn field_at(
    type_: &Type,
    index: usize,
    context: Definitions<'_>,
    error_level: ErrorLevel,
) -> Result<(usize, Option<usize>, Type)> {
    let memory_layout = type_.memory_layout(context)?;
    match &memory_layout.kind {
        MemoryLayoutKind::StructOrTuple(layout) => {
            let field = layout
                .fields
                .get(index)
                .context(error_level, "invalid field index")?;
            Ok((field.offset, field.layout.size, field.type_.clone()))
        }
        MemoryLayoutKind::Union(layout) => {
            let field = layout
                .fields
                .get(index)
                .context(error_level, "invalid field index")?;
            Ok((field.offset, field.layout.size, field.type_.clone()))
        }
        MemoryLayoutKind::Array(layout) => {
            let offset = layout.stride * index;
            let size = layout
                .item_layout
                .size
                .context(error_level, "unsized array item")?;
            Ok((offset, Some(size), layout.item_type.clone()))
        }
        MemoryLayoutKind::Enum(_) | MemoryLayoutKind::Single => {
            bail!(error_level, "`{type_}` has no fields")
        }
    }
}

/// The value a box owns, and its type, given the memory of the `Box<T, A>` itself.
///
/// A box is `Box(Unique<T>, A)`, `Unique { pointer: NonNull<T>, .. }` and
/// `NonNull { pointer: *const T }`, so the pointer is field `0` three levels down. Following it
/// is then an ordinary deref.
pub fn box_pointee(
    memory: &MemoryRef,
    box_type: &Type,
    context: Definitions<'_>,
    error_level: ErrorLevel,
) -> Result<(MemoryRef, Type)> {
    let mut memory = memory.clone();
    let mut type_ = box_type.clone();
    for _ in 0..3 {
        let (offset, size, field_type) = field_at(&type_, 0, context, error_level)?;
        let size = size.context(error_level, "unsized pointer field in a box")?;
        memory = memory.slice(offset..offset + size)?;
        type_ = field_type;
    }
    let target = type_
        .pointee()
        .context(error_level, "a box does not hold a pointer")?;
    load_pointee(&memory, target, context)
}

/// The type of the field at `index`, for a struct, tuple or array.
pub(super) fn field_type_at(
    type_: &Type,
    index: usize,
    context: Definitions<'_>,
    error_level: ErrorLevel,
) -> Result<Type> {
    let field_types: Vec<Type> = match type_ {
        Type::Struct(struct_type) => {
            // Type should be concrete - no `Knowns` needed.
            let definition = struct_type.struct_definition(context, &Knowns::EMPTY, error_level)?;
            let fields = definition.fields();
            (0..fields.len())
                .map(|index| fields.field_type(index).cloned())
                .collect::<Result<_>>()?
        }
        Type::Union(union_type) => {
            // Type should be concrete - no `Knowns` needed.
            let definition = union_type.union_definition(context, &Knowns::EMPTY, error_level)?;
            let fields = definition.fields();
            (0..fields.len())
                .map(|index| fields.field_type(index).cloned())
                .collect::<Result<_>>()?
        }
        Type::Tuple(tuple) => tuple.fields().to_vec(),
        Type::Array(array) => {
            return Ok(array.item().clone());
        }
        _ => bail!(error_level, "`{type_}` has no fields"),
    };
    field_types
        .get(index)
        .context(error_level, "no such field")
        .cloned()
}

/// The type of what lives at `place`, which must be a [flag path](Place::flag_path).
///
/// Unlike `Place::resolve` this needs no frame: it walks types only, which is what lets both
/// the flag-collection pass and frame layout ask about a place before anything runs.
///
/// `None` means the answer depends on which variant of an enum is live. A field of an enum has
/// one type per variant and only the discriminant says which, so nothing static can name it --
/// callers treat that as "assume the worst" rather than as an error.
pub fn type_of_place(
    locals: &IndexMap<LocalId, Type>,
    place: &Place,
    context: Definitions<'_>,
) -> Result<Option<Type>> {
    let mut type_ = locals
        .get(&place.local)
        .context(ErrorLevel::Detailed, "unknown local")
        .or_err_span(place.local.ident())?
        .clone();
    for projection in &place.projections {
        match projection {
            Projection::BoxDeref => {
                type_ = type_
                    .box_target()
                    .context(
                        ErrorLevel::Detailed,
                        "box projection of a type that is not a box",
                    )
                    .or_err_span(place.local.ident())?
                    .clone();
                continue;
            }
            Projection::Field { index, .. } => {
                if matches!(type_, Type::Enum(_)) {
                    return Ok(None);
                }
                type_ = field_type_at(&type_, *index, context, ErrorLevel::Detailed)
                    .or_err_span(place.local.ident())?;
            }
            Projection::Deref | Projection::Index(_) => bail!(
                ErrorLevel::Detailed,
                "`{place}` is not a field path or box content, so it has no static type"
            ),
        }
    }
    Ok(Some(type_))
}
