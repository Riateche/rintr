use {crate::type_check::LocalId, indexmap::IndexMap, std::ops::Range};

/// Where each local and each initialization flag lives in a call frame.
///
/// Computed from `locals` and the body's flag table alone -- there is nothing else to lay out,
/// because every value in the body has a local to live in.
#[derive(Debug, Clone)]
pub struct FrameLayout {
    pub locals: IndexMap<LocalId, Range<usize>>,
    /// The bytes the initialization flags occupy: one per flag, in flag order.
    /// A new frame zeroes the whole
    /// range in one write, and a flag's subtree is a sub-range of it.
    pub init_flags_memory: Range<usize>,
    pub size: usize,
    /// What the frame's first byte has to be aligned to for every local inside it to land on
    /// its own alignment.
    pub alignment: usize,
}

// Memory reserved in each call frame for storing `&self`
// argument for drop calls.
pub const DROP_ARG_MEMORY: Range<usize> = 0..size_of::<usize>();
