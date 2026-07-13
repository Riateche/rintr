use {
    crate::{
        Error, ErrorId,
        context::InterpreterContext,
        error::unsupported,
        executor::{ExpressionOutput, execute_expression},
        name_resolver::{PathContext, resolve_path_as_enum_variant},
        pass_control_flow,
        scope_path::ScopePath,
        type_::{Type, TypeHint},
        value::EnumValue,
    },
    anyhow::bail,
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
                    bail!(unsupported(qself, "qself"));
                }
                // TODO: resolve to any pattern, not just enum variants.
                let enum_variant = resolve_path_as_enum_variant(
                    context,
                    scope_path,
                    &pat_path.path,
                    PathContext::Expression,
                )?;
                let Type::Enum(value_type) = value_type else {
                    bail!(unsupported(&arm.pat, "matching on non-enum"));
                };
                if value_type.enum_scope_path() != &enum_variant.enum_scope {
                    bail!(Error::new(
                        ErrorId::TypeMismatch,
                        &expr_match.expr,
                        format!(
                            "type mismatch: expected enum `{}`, provided enum `{}`",
                            enum_variant.enum_scope, value_type
                        ),
                        "type mismatch",
                    ));
                }
                value.with(&expr_match.expr, |value| {
                    value.downcast_ref::<EnumValue>().is_some_and(|e| {
                        e.variant_definition().enum_scope_path() == &enum_variant.enum_scope
                            && e.variant_definition().ident() == &enum_variant.variant
                    })
                })?
            }
            _ => {
                bail!(unsupported(&arm.pat, "match pattern"));
            }
        };
        if matched {
            return execute_expression(context, scope_path, &arm.body, type_hint);
        }
    }
    Err(Error::new(
        ErrorId::NonExhaustivePatterns,
        expr_match,
        "non-exhaustive patterns",
        "value did not match any match arm",
    )
    .into())
}
