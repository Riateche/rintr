use {
    crate::{
        error::Result,
        executor::{ExpressionOutput, control_flow::ContinueRequest},
    },
    syn::spanned::Spanned,
};

pub fn execute_continue_expression(expr_continue: &syn::ExprContinue) -> Result<ExpressionOutput> {
    Ok(ExpressionOutput::Continue(ContinueRequest {
        span: expr_continue.span().into_owned(),
        label: expr_continue.label.clone().map(Into::into),
    }))
}
