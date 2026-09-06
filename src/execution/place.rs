//! Where a value lives.

use {
    crate::{ErrorLevel, Result, packages::Definitions, type_::Type, type_check::LocalId},
    indexmap::IndexMap,
    proc_macro2::Span,
    std::fmt::{Display, Write},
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
                Projection::Deref => string = format!("*{string}"),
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
}

/// A transformation of a place.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Projection {
    /// Access to a field of a struct, struct-like variant, or tuple value.
    Field {
        index: usize,
        /// Only for display purposes.
        name: Option<Ident>,
    },
    /// Derefernce of a reference or pointer.
    Deref,
    // Nothing constructs this yet: indexing is not lowerable until `Index` promotes to a
    // call during analysis. The variant is here because the shape is settled.
    // TODO: impl slices
    #[allow(dead_code)]
    Index(Place),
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
}

impl Place {
    /// Visit this place and any place nested in an index projection.
    pub fn for_each_place(&self, f: &mut impl FnMut(&Place)) {
        f(self);
        for projection in &self.projections {
            if let Projection::Index(index) = projection {
                index.for_each_place(f);
            }
        }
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
}

impl Operand {
    pub fn new(place: Place, span: Span, type_: Type) -> Self {
        Self { place, span, type_ }
    }

    pub fn for_each_place(&self, f: &mut impl FnMut(&Place)) {
        self.place.for_each_place(f);
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            place: self.place.clone(),
            span: self.span.clone(),
            type_: self
                .type_
                .substitute_params(context, span, mapping, error_level)?,
        })
    }
}
