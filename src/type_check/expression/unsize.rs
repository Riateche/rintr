//! An array viewed as a slice: `[T; N]` seen as `[T]`, at the same memory.
//!
//! Rust calls this an unsizing coercion, and it is not a dereference -- but every search
//! that looks *through* a type (method probing, argument coercion, index lookup) wants it
//! where a `Deref` step would be, so it is carried as one and materialized here.
//!
//! The node is transparent: it lowers to its base's place unchanged. Nothing happens at run
//! time until a reference is taken of it, and that is where the length is written.

use {
    crate::{
        definitions::ParamMapping,
        error::{ErrorLevel, Result},
        packages::Definitions,
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnsizeExpression {
    pub base: Box<Expression>,
}

impl UnsizeExpression {
    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        self.base.resolve(context)?;
        // Only an array unsizes. Anything else is either not settled yet, in which case a
        // later iteration will get here again, or a node this one should never have wrapped.
        if let Type::Array(array) = &self.base.type_ {
            let target = Type::new_slice(array.item().clone());
            context.equalize_types(
                self_type,
                &self.base.syn_repr.span(),
                &target,
                Some(&self.base.syn_repr.span()),
            )?;
        }
        Ok(())
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context, mapping, error_level)?),
        })
    }
}
