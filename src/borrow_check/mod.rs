//! The borrow checker.
//!
//! It runs on a lowered [`Body`](crate::execution::Body). The body is a tree, so the first
//! step is to flatten it into a [control-flow graph](Cfg), which is what the rest works on.

mod cfg;

pub use self::cfg::Cfg;

/// Something the borrow checker does not model.
///
/// A body it cannot model is left unchecked rather than checked wrongly.
#[derive(Debug)]
pub struct Unsupported(pub String);
