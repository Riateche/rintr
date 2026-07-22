use {
    crate::{
        Error, ErrorId, ScopePath,
        context::InterpreterContext,
        executor::{ExpressionOutput, execute_expression, member_text},
        pass_control_flow,
        type_::TypeHint,
        value::{FieldsValueKind, StructValue, TupleValue},
    },
    anyhow::bail,
    cadd::convert::IntoType,
};

pub fn execute_field_access(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &syn::ExprField,
    _type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let base = pass_control_flow!(execute_expression(
        context,
        scope_path,
        &expr.base,
        &TypeHint::Infer
    )?);
    let base = base.try_read(&expr.base)?;

    let base_type = base.type_();

    let field_value = if let Some(base) = base.downcast_ref::<StructValue>() {
        match &expr.member {
            syn::Member::Named(ident) => match base.fields() {
                FieldsValueKind::Named(fields) => fields.get(ident),
                FieldsValueKind::Unnamed(_) | FieldsValueKind::Unit => None,
            },
            syn::Member::Unnamed(index) => match base.fields() {
                FieldsValueKind::Unnamed(fields) => index
                    .index
                    .try_into_type::<usize>()
                    .ok()
                    .and_then(|index| fields.get(index)),
                FieldsValueKind::Named(_) | FieldsValueKind::Unit => None,
            },
        }
    } else if let Some(base) = base.downcast_ref::<TupleValue>() {
        match &expr.member {
            syn::Member::Named(_) => None,
            syn::Member::Unnamed(index) => index
                .index
                .try_into_type::<usize>()
                .ok()
                .and_then(|index| base.fields().get(index)),
        }
    } else {
        bail!(Error::new(
            ErrorId::ExpectedStruct,
            &expr.base,
            format!("{} doesn't have fields", base_type),
            "invalid field access",
        ));
    };

    let field_value = field_value
        .ok_or_else(|| {
            Error::new(
                ErrorId::UnresolvedName,
                &expr.base,
                format!(
                    "no field `{}` on {}",
                    member_text(&expr.member),
                    base_type.description_for_error(),
                ),
                "unknown field",
            )
        })?
        .clone_handle(); // TODO: pass by value or ref?

    Ok(ExpressionOutput::Value(field_value))
}
