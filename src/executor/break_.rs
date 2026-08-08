use {
    crate::{
        ScopePath,
        error::Result,
        executor::{
            ExecutionContext, ExpressionOutput, control_flow::BreakRequest, execute_expression,
        },
        pass_control_flow,
        type_::TypeHint,
    },
    syn::spanned::Spanned,
};

pub fn execute_break_expression(
    context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr_break: &syn::ExprBreak,
) -> Result<ExpressionOutput> {
    let value = if let Some(value_expr) = &expr_break.expr {
        // TODO: pass expected return types of loops
        Some(pass_control_flow!(execute_expression(
            context,
            scope_path,
            value_expr,
            &TypeHint::Infer
        )?))
    } else {
        None
    };
    Ok(ExpressionOutput::Break(BreakRequest {
        span: if let Some(value_expr) = &expr_break.expr {
            value_expr.span().into_owned()
        } else {
            expr_break.span().into_owned()
        },
        label: expr_break.label.clone().map(Into::into),
        value,
    }))
}
