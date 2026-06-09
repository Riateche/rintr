use {
    crate::{
        context::InterpreterContext,
        executor::execute_expression,
        scope::ScopePath,
        value::{DeferredDeref, ValueBox},
    },
    syn::ExprAssign,
};

pub fn execute_assign_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprAssign,
) -> anyhow::Result<ValueBox> {
    // Right side is evaluated before left side.
    let right = execute_expression(context, scope_path, &expr.right)?.into_inner(&expr.right)?;
    let left = execute_expression(context, scope_path, &expr.left)?;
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

    Ok(ValueBox::new(()))
}
