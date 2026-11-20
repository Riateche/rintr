use serde::{Deserialize, Serialize};

/// How a binding takes the value it matches.
///
/// If a binding mode keyword (`ref`, `ref mut`, or `move`) is not specified in the pattern,
/// the binding mode starts as [`Move`](Self::Move) and changes when a pattern that is not a reference
/// pattern matches a reference: the reference is followed, and the bindings below borrow
/// what they match instead of moving it out from behind the reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BindingMode {
    /// The entire value.
    Move,
    /// `ref x`: a shared reference to the value.
    Ref,
    /// `ref mut x`: a mutable reference to the value.
    RefMut,
}

impl BindingMode {
    /// The mode below a reference that was followed implicitly.
    ///
    /// A shared reference anywhere on the way makes everything below shared, whatever
    /// follows it.
    #[must_use]
    pub fn behind_reference(self, is_mutable: bool) -> Self {
        match (self, is_mutable) {
            (Self::Ref, _) | (_, false) => Self::Ref,
            (Self::Move | Self::RefMut, true) => Self::RefMut,
        }
    }

    /// `Some(is_mutable)` for a mode that borrows, `None` for the one that takes the value.
    pub fn by_ref_mutability(self) -> Option<bool> {
        match self {
            Self::Move => None,
            Self::Ref => Some(false),
            Self::RefMut => Some(true),
        }
    }
}
