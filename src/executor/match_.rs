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
        value::{EnumValue, ValueBox},
    },
    anyhow::bail,
    indexmap::IndexMap,
    syn::{ExprMatch, Ident, spanned::Spanned},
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
    for arm in &expr_match.arms {
        let matched = try_match(context, scope_path, &value, &expr_match.expr, &arm.pat)?.is_some();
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

pub fn try_match(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    value: &ValueBox,
    value_span: &impl Spanned,
    pattern: &syn::Pat,
) -> anyhow::Result<Option<IndexMap<Ident, ValueBox>>> {
    //let mut vars = IndexMap::default();
    let value_type = value.type_();
    match pattern {
        syn::Pat::Wild(_) => Ok(Some(IndexMap::new())),
        syn::Pat::Path(pattern) => {
            if let Some(qself) = &pattern.qself {
                bail!(unsupported(qself, "qself"));
            }
            // TODO: resolve to any pattern, not just enum variants.
            let enum_variant = resolve_path_as_enum_variant(
                context,
                scope_path,
                pattern.qself.as_ref(),
                &pattern.path,
                PathContext::Expression,
            )?;
            let Type::Enum(value_type) = value_type else {
                bail!(unsupported(&pattern, "matching on non-enum"));
            };
            if value_type.enum_scope_path() != &enum_variant.enum_scope {
                bail!(Error::new(
                    ErrorId::TypeMismatch,
                    value_span,
                    format!(
                        "type mismatch: expected enum `{}`, provided enum `{}`",
                        enum_variant.enum_scope, value_type
                    ),
                    "type mismatch",
                ));
            }
            let matches = value.with(value_span, |value| {
                value.downcast_ref::<EnumValue>().is_some_and(|e| {
                    e.variant_definition().enum_scope_path() == &enum_variant.enum_scope
                        && e.variant_definition().ident() == &enum_variant.variant
                })
            })?;
            if matches {
                Ok(Some(IndexMap::new()))
            } else {
                Ok(None)
            }
        }
        // syn::Pat::Const(expr_const) => todo!(),
        // syn::Pat::Ident(pat_ident) => todo!(),
        // syn::Pat::Lit(expr_lit) => todo!(),
        // syn::Pat::Macro(expr_macro) => todo!(),
        // syn::Pat::Or(pat_or) => todo!(),
        // syn::Pat::Paren(pat_paren) => todo!(),
        // syn::Pat::Range(expr_range) => todo!(),
        // syn::Pat::Reference(pat_reference) => todo!(),
        // syn::Pat::Rest(pat_rest) => todo!(),
        // syn::Pat::Slice(pat_slice) => todo!(),
        // syn::Pat::Struct(pat_struct) => todo!(),
        // syn::Pat::Tuple(pat_tuple) => todo!(),
        // syn::Pat::TupleStruct(pat_tuple_struct) => todo!(),
        // syn::Pat::Type(pat_type) => todo!(),
        // syn::Pat::Verbatim(token_stream) => todo!(),
        _ => bail!(unsupported(pattern, format!("pattern: {pattern:?}"))),
    }
}
