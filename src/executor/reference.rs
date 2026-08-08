use {
    crate::{
        error::Result,
        executor::{ExecutionContext, ExpressionOutput, execute_expression},
        pass_control_flow,
        scope_path::ScopePath,
        type_::{Type, TypeHint},
        value::{RefMutValue, RefValue, ValueBox},
    },
    syn::ExprReference,
};

pub fn execute_reference_expression(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr: &ExprReference,
    type_hint: &TypeHint,
) -> Result<ExpressionOutput> {
    let expected_target_type = &type_hint.map_type(|expected_type| match expected_type {
        Type::Ref { target } | Type::RefMut { target } => Some((**target).clone()),
        _ => None,
    });
    let target = pass_control_flow!(execute_expression(
        context.reborrow(),
        scope_path,
        &expr.expr,
        expected_target_type
    )?);
    let value = if expr.mutability.is_some() {
        ValueBox::new(RefMutValue::new(&expr.expr, &target)?)
    } else {
        ValueBox::new(RefValue::new(&expr.expr, &target)?)
    };
    context
        .binding_frames
        .last_mut()?
        .extend_lifetime_until_end_of_statement(target);
    Ok(ExpressionOutput::Value(value))
}
