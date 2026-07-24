use {
    crate::{
        Error, ErrorId, ScopePath,
        executor::{
            ExecutionContext, ExpressionOutput, execute_expression,
            syn_type_to_type_with_binding_frames,
        },
        name_resolver::PathContext,
        pass_control_flow,
        type_::TypeHint,
    },
    anyhow::bail,
};

pub fn execute_cast_expression(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr: &syn::ExprCast,
    _type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    // TODO: if `expr.ty` is not fully specified, use both `expr.ty` and `type_hint`
    // to derive destination type.
    let destination_type = syn_type_to_type_with_binding_frames(
        context.interpreter,
        scope_path,
        &expr.ty,
        Some(&*context.binding_frames),
        PathContext::Expression,
    )?;

    let source = pass_control_flow!(execute_expression(
        context.reborrow(),
        scope_path,
        &expr.expr,
        &TypeHint::Infer
    )?);

    bail!(Error::new(
        ErrorId::InvalidCast,
        expr,
        format!(
            "unable to cast from {} to {}",
            source.type_().description_for_error(),
            destination_type.description_for_error()
        ),
        "an `as` expression can only be used to convert between primitive types or to coerce to a specific trait object"
    ));
}
