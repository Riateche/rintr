use {
    crate::{
        Error, ErrorId,
        context::InterpreterContext,
        error::unsupported,
        executor::{ExpressionOutput, execute_expression},
        name_resolver::resolve_path_as_enum_variant,
        pass_control_flow,
        scope_path::ScopePath,
        type_::{Type, TypeHint},
        value::EnumValue,
    },
    syn::ExprMatch,
};

pub fn execute_match_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_match: &ExprMatch,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let value = pass_control_flow!(execute_expression(
        context,
        scope_path,
        &expr_match.expr,
        &TypeHint::Infer
    )?);
    let value_type = value.type_();
    for arm in &expr_match.arms {
        let matched = match &arm.pat {
            syn::Pat::Wild(_) => true,
            syn::Pat::Path(pat_path) => {
                if let Some(qself) = &pat_path.qself {
                    return Err(unsupported(qself, "qself").into());
                }
                // TODO: resolve to any pattern, not just enum variants.
                let enum_variant =
                    resolve_path_as_enum_variant(context, scope_path, &pat_path.path)?;
                let Type::Enum(value_type) = value_type else {
                    return Err(unsupported(&arm.pat, "matching on non-enum").into());
                };
                if value_type.scope_path() != &enum_variant.enum_scope {
                    return Err(Error::single(
                        ErrorId::TypeMismatch,
                        &expr_match.expr,
                        format!(
                            "type mismatch: expected enum `{}`, provided enum `{}`",
                            enum_variant.enum_scope, value_type
                        ),
                        "type mismatch".into(),
                    )
                    .into());
                }
                value.with(&expr_match.expr, |value| {
                    value.downcast_ref::<EnumValue>().is_some_and(|e| {
                        e.variant_definition().enum_scope_path() == &enum_variant.enum_scope
                            && e.variant_definition().ident() == &enum_variant.variant
                    })
                })?
            }
            _ => {
                return Err(unsupported(&arm.pat, "match pattern").into());
            }
        };
        if matched {
            return execute_expression(context, scope_path, &arm.body, type_hint);
        }
    }
    Err(Error::single(
        ErrorId::NonExhaustivePatterns,
        expr_match,
        "non-exhaustive patterns".into(),
        "value did not match any match arm".into(),
    )
    .into())
}
