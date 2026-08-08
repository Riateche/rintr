use {
    crate::{
        error::Result,
        executor::{ExecutionContext, ExpressionOutput, execute_expression},
        pass_control_flow,
        scope_path::ScopePath,
        type_::TypeHint,
        value::DeferredDeref,
    },
    syn::ExprAssign,
};

pub fn execute_assign_expression(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr: &ExprAssign,
) -> Result<ExpressionOutput> {
    // Right side is evaluated before left side.
    // TODO: determine type of `left` and provide it as type hint for `right`.
    let right = pass_control_flow!(execute_expression(
        context.reborrow(),
        scope_path,
        &expr.right,
        &TypeHint::Infer
    )?)
    .into_inner(&expr.right)?;
    let left = pass_control_flow!(execute_expression(
        context,
        scope_path,
        &expr.left,
        &TypeHint::Infer
    )?);
    let mut left = left.try_write(&expr.left)?;
    if let Some(deferred) = left.downcast_mut::<DeferredDeref>() {
        deferred.with_deref_mut(&expr.left, true, |left| {
            *left = right;
            Ok(())
        })?;
    } else {
        // TODO: validate place expression.
        *left = right;
    }

    Ok(ExpressionOutput::unit())
}
