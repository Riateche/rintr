use {
    crate::{
        context::InterpreterContext,
        executor::execute_expression,
        scope::ScopePath,
        type_::Type,
        value::{RefMutValue, RefValue, ValueBox},
    },
    syn::ExprReference,
};

pub fn execute_reference_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprReference,
    expected_type: Option<&Type>,
) -> anyhow::Result<ValueBox> {
    let expected_target_type = expected_type.and_then(|expected_type| match expected_type {
        Type::Ref { target } | Type::RefMut { target } => Some(&**target),
        _ => None,
    });
    let target = execute_expression(context, scope_path, &expr.expr, expected_target_type)?;
    if expr.mutability.is_some() {
        Ok(ValueBox::new(RefMutValue::new(&expr.expr, &target)?))
    } else {
        Ok(ValueBox::new(RefValue::new(&expr.expr, &target)?))
    }
}
