use {
    crate::{
        ScopePath,
        error::Result,
        executor::{
            ExecutionContext, ExpressionOutput, control_flow::ReturnRequest, execute_expression,
        },
        pass_control_flow,
        type_::TypeHint,
    },
    syn::spanned::Spanned,
};

pub fn execute_return_expression(
    context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr_return: &syn::ExprReturn,
) -> Result<ExpressionOutput> {
    let value = if let Some(value_expr) = &expr_return.expr {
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
    Ok(ExpressionOutput::Return(ReturnRequest {
        span: if let Some(value_expr) = &expr_return.expr {
            value_expr.span().into_owned()
        } else {
            expr_return.span().into_owned()
        },
        value,
    }))
}
