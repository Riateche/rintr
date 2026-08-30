//! Where a value lives.

use {
    crate::executable::LocalId,
    serde::{Deserialize, Serialize},
    syn::Ident,
};

/// A local, optionally narrowed by projections (e.g. field accessors, deref).
///
/// For every executble expression or block, a known output `Place` is provided.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub local: LocalId,
    pub projections: Vec<Projection>,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Projection {
    /// Access to a field of a struct, struct-like variant, or tuple value.
    Field {
        index: usize,
        /// Only for display purposes.
        name: Option<Ident>,
    },
    /// Derefernce of a reference or pointer.
    Deref,
    // TODO: impl slices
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
