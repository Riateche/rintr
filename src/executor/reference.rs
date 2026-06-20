use {
    crate::{
        context::InterpreterContext,
        executor::{ExpressionOutput, execute_expression},
        pass_control_flow,
        scope_path::ScopePath,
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
) -> anyhow::Result<ExpressionOutput> {
    let expected_target_type = expected_type.and_then(|expected_type| match expected_type {
        Type::Ref { target } | Type::RefMut { target } => Some(&**target),
        _ => None,
    });
    let target = pass_control_flow!(execute_expression(
        context,
        scope_path,
        &expr.expr,
        expected_target_type
    )?);
    if expr.mutability.is_some() {
        Ok(ExpressionOutput::Value(ValueBox::new(RefMutValue::new(
            &expr.expr, &target,
        )?)))
    } else {
        Ok(ExpressionOutput::Value(ValueBox::new(RefValue::new(
            &expr.expr, &target,
        )?)))
    }
}
