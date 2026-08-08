use {
    crate::{
        ScopePath, bail1,
        error::{Error, ErrorId, Result},
        executor::{ExecutionContext, ExpressionOutput, execute_expression, member_text},
        pass_control_flow,
        type_::TypeHint,
        value::{FieldsValueKind, RefMutValue, RefValue, StructValue, TupleValue},
    },
    cadd::convert::IntoType,
};

pub fn execute_field_access(
    context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr: &syn::ExprField,
    _type_hint: &TypeHint,
) -> Result<ExpressionOutput> {
    let error_level = context.error_level;
    let base = pass_control_flow!(execute_expression(
        context,
        scope_path,
        &expr.base,
        &TypeHint::Infer
    )?);
    let mut base = base.try_write(&expr.base)?;

    let base_type = base.type_();

    let mut ref_target = None;
    let mut ref_mut_target = None;
    let base_dereffed = if let Some(base) = base.downcast_ref::<RefValue>() {
        let target = ref_target.insert(base.target(&expr.base)?);
        &**target
    } else if let Some(base) = base.downcast_mut::<RefMutValue>() {
        let target = ref_mut_target.insert(base.target_mut(&expr.base)?);
        &**target
    } else {
        &*base
    };

    let field_value = if let Some(base) = base_dereffed.downcast_ref::<StructValue>() {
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
        bail1!(Error::new(
            ErrorId::ExpectedStruct,
            &expr.base,
            format!("{} doesn't have fields", base_type),
            "invalid field access",
            error_level,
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
                error_level,
            )
        })?
        .clone_handle(); // TODO: pass by value or ref?

    Ok(ExpressionOutput::Value(field_value))
}
