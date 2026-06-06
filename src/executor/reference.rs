use {
    crate::{
        context::InterpreterContext,
        executor::execute_expression,
        scope::ScopePath,
        value::{Ref, RefMut, ValueBox},
    },
    syn::ExprReference,
};

pub fn execute_reference_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprReference,
) -> anyhow::Result<ValueBox> {
    let target = execute_expression(context, scope_path, &expr.expr)?;
    if expr.mutability.is_some() {
        Ok(ValueBox::new(RefMut::new(&expr.expr, &target)?))
    } else {
        Ok(ValueBox::new(Ref::new(&expr.expr, &target)?))
    }
}
