//! Where a value lives.

use {
    crate::executable::LocalId,
    serde::{Deserialize, Serialize},
};

/// A location: a local, optionally narrowed by projections.
///
/// Every operand in this representation is a place. Anything that would be a nested
/// sub-expression in the analysed body has been lifted into a local of its own, so there is
/// no such thing as "the value of a subexpression" to talk about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub local: LocalId,
    pub projections: Vec<Projection>,
}

impl Place {
    /// The whole of a local.
    pub fn local(local: LocalId) -> Self {
        Self {
            local,
            projections: Vec::new(),
        }
    }

    pub fn project(mut self, projection: Projection) -> Self {
        self.projections.push(projection);
        self
    }

    /// Whether this place is a whole local rather than a part of one.
    pub fn is_whole_local(&self) -> bool {
        self.projections.is_empty()
    }
}

/// A step from a place to a part of it.
///
/// Field access is by position: names are resolved during lowering, so a struct field and a
/// tuple field are the same thing here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Projection {
    Field(usize),
    Deref,
    Index(Place),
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
