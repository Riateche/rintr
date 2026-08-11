use crate::analysis::Expression;

// NOTE: range patterns are not supported yet, so this type is never constructed
// and `Pattern::resolve` rejects it.
#[derive(Debug, Clone)]
pub struct RangePattern {
    pub start: Option<Box<Expression>>,
    // from syn_repr: limits
    pub end: Option<Box<Expression>>,
    pub syn_repr: syn::PatRange,
}
