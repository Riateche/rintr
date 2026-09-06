use {crate::type_check::LocalId, indexmap::IndexMap, std::ops::Range};

/// Where each local lives in a call frame.
///
/// Computed from `locals` alone -- there is nothing else to lay out, because every value in
/// the body has a local to live in. That is what retires the tree walk `populate_stack_space`
/// had to do, and why the layout no longer has to be recomputed after substitution for any
/// reason other than the types changing size.
#[derive(Debug, Clone)]
pub struct FrameLayout {
    pub locals: IndexMap<LocalId, Range<usize>>,
    pub size: usize,
}

// Memory reserved in each call frame for storing `&self`
// argument for drop calls.
pub const DROP_ARG_MEMORY: Range<usize> = 0..size_of::<usize>();
