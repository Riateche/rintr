//! An array viewed as a slice: `[T; N]` seen as `[T]`, at the same memory.
//!
//! Rust calls this an unsizing coercion, and it is not a dereference -- but every search
//! that looks *through* a type (method probing, argument coercion, index lookup) wants it
//! where a `Deref` step would be, so it is carried as one and materialized here.
//!
//! The node is transparent: it lowers to its base's place unchanged. Nothing happens at run
//! time until a reference is taken of it, and that is where the length is written.

use {
    crate::{definitions::SubstitutionContext, error::Result, type_check::expression::Expression},
    serde::{Deserialize, Serialize},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnsizeExpression {
    pub base: Box<Expression>,
}

impl UnsizeExpression {
    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context)?),
        })
    }
}
