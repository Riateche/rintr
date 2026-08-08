use {
    crate::{
        analysis::LocalBindingIdent,
        bail1,
        binding::BindingFrameKind,
        error::{Context1, Error, ErrorId, Result, unsupported},
        executor::{
            ExecutionContext, ExpressionOutput, execute_expression, missing_fields_error_text,
        },
        name_resolver::{PathContext, resolve_path_as_enum_variant},
        pass_control_flow,
        scope_path::{ScopePath, ScopePathComponent},
        type_::{Type, TypeHint},
        value::{EnumValue, FieldsValueKind, ValueBox},
    },
    cadd::convert::{IntoType, SaturatingInto},
    indexmap::IndexMap,
    proc_macro2::Span,
    std::collections::{HashMap, hash_map},
    syn::{ExprMatch, spanned::Spanned},
};

pub fn execute_match_expression(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr_match: &ExprMatch,
    type_hint: &TypeHint,
) -> Result<ExpressionOutput> {
    let value = pass_control_flow!(execute_expression(
        context.reborrow(),
        scope_path,
        &expr_match.expr,
        &TypeHint::Infer
    )?);
    for arm in &expr_match.arms {
        if let Some(vars) = try_match(
            context.reborrow(),
            scope_path,
            &value,
            &expr_match.expr,
            &arm.pat,
        )? {
            let new_scope_path = scope_path.join(ScopePathComponent::match_arm(arm));
            let binding_frame = context
                .binding_frames
                .push_frame(BindingFrameKind::Block, new_scope_path.clone());
            binding_frame.add_bindings(vars);
            let output = execute_expression(context.reborrow(), scope_path, &arm.body, type_hint);
            context.binding_frames.pop_frame()?;
            return output;
        }
    }
    Err(Error::new(
        ErrorId::NonExhaustivePatterns,
        expr_match,
        "non-exhaustive patterns",
        "value did not match any match arm",
        context.error_level,
    ))
}

pub fn try_match(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    value: &ValueBox,
    value_span: &impl Spanned,
    pattern: &syn::Pat,
) -> Result<Option<IndexMap<LocalBindingIdent, ValueBox>>> {
    let mut vars = IndexMap::default();
    let value_type = value.type_();
    match pattern {
        syn::Pat::Wild(_) => Ok(Some(IndexMap::new())),
        syn::Pat::Path(pattern) => {
            // TODO: resolve to any pattern, not just enum variants.
            let enum_variant = resolve_path_as_enum_variant(
                context.interpreter,
                context.binding_frames,
                scope_path,
                pattern.qself.as_ref(),
                &pattern.path,
                PathContext::Expression,
                context.error_level,
            )?;
            let Type::Enum(value_type) = value_type else {
                bail1!(unsupported(
                    &pattern,
                    "matching on non-enum",
                    context.error_level
                ));
            };
            if value_type.enum_scope_path() != &enum_variant.enum_scope {
                bail1!(Error::new(
                    ErrorId::TypeMismatch,
                    value_span,
                    format!(
                        "type mismatch: expected enum `{}`, provided enum `{}`",
                        enum_variant.enum_scope, value_type
                    ),
                    "type mismatch",
                    context.error_level,
                ));
            }
            let value = value.try_read(value_span)?;
            if let Some(value) = value.downcast_ref::<EnumValue>() {
                if value.variant_definition().enum_scope_path() != &enum_variant.enum_scope {
                    bail1!(
                        context.error_level,
                        "value stored in type doesn't match value returned by type_()"
                    );
                }
                if value.variant_definition().ident() != &enum_variant.variant {
                    return Ok(None);
                }
                if !value.variant_definition().fields().is_unit() {
                    bail1!(Error::new(
                        ErrorId::PatternMismatch,
                        &pattern.path,
                        format!(
                            "expected unit struct, unit variant or constant, found {}",
                            value.variant_definition().description_for_error(),
                        ),
                        "pattern mismatch",
                        context.error_level,
                    ));
                }
                Ok(Some(IndexMap::new()))
            } else {
                bail1!(Error::new(
                    ErrorId::TypeMismatch,
                    value_span,
                    format!(
                        "type mismatch: expected enum `{}`, provided enum `{}`",
                        enum_variant.enum_scope, value_type
                    ),
                    "type mismatch",
                    context.error_level,
                ));
            }
        }
        syn::Pat::TupleStruct(pattern) => {
            // TODO: resolve to any pattern, not just enum variants.
            let enum_variant = resolve_path_as_enum_variant(
                context.interpreter,
                context.binding_frames,
                scope_path,
                pattern.qself.as_ref(),
                &pattern.path,
                PathContext::Expression,
                context.error_level,
            )?;
            let Type::Enum(value_type) = value_type else {
                bail1!(unsupported(
                    &pattern,
                    "matching on non-enum",
                    context.error_level
                ));
            };
            if value_type.enum_scope_path() != &enum_variant.enum_scope {
                bail1!(Error::new(
                    ErrorId::TypeMismatch,
                    value_span,
                    format!(
                        "type mismatch: expected enum `{}`, provided enum `{}`",
                        enum_variant.enum_scope, value_type
                    ),
                    "type mismatch",
                    context.error_level,
                ));
            }
            let value = value.try_read(value_span)?;
            if let Some(value) = value.downcast_ref::<EnumValue>() {
                if value.variant_definition().enum_scope_path() != &enum_variant.enum_scope {
                    bail1!(
                        context.error_level,
                        "value stored in type doesn't match value returned by type_()"
                    );
                }
                if value.variant_definition().ident() != &enum_variant.variant {
                    return Ok(None);
                };
                let FieldsValueKind::Unnamed(fields) = value.fields() else {
                    bail1!(Error::new(
                        ErrorId::PatternMismatch,
                        &pattern.path,
                        format!(
                            "expected tuple struct or tuple variant, found {}",
                            value.variant_definition().description_for_error(),
                        ),
                        "pattern mismatch",
                        context.error_level,
                    ));
                };
                let mut fields_iter = fields.iter();
                let mut rest = None;
                let num_real_fields = pattern
                    .elems
                    .iter()
                    .filter(|v| !matches!(v, syn::Pat::Rest(_)))
                    .count();
                for elem in &pattern.elems {
                    if matches!(elem, syn::Pat::Rest(_)) {
                        if let Some(old_span) = &rest {
                            bail1!(
                                Error::new(
                                    ErrorId::InvalidPattern,
                                    value_span,
                                    "`..` can only be used once per tuple struct pattern",
                                    "duplicate item",
                                    context.error_level,
                                )
                                .with_detail(old_span, "previously used here")
                            );
                        }
                        rest = Some(elem.span().clone().into_owned());
                        continue;
                    }
                    let value = fields_iter.next().ok_or_else(|| {
                        Error::new(
                            ErrorId::InvalidPattern,
                            pattern,
                            format!(
                                "this pattern has {} fields, \
                                but the corresponding {} has {} fields",
                                num_real_fields,
                                value.variant_definition().description_for_error(),
                                fields.len()
                            ),
                            "too many fields",
                            context.error_level,
                        )
                    })?;
                    match try_match(context.reborrow(), scope_path, value, value_span, elem)? {
                        Some(new_vars) => vars.extend(new_vars),
                        None => return Ok(None),
                    }
                }
                if fields_iter.next().is_some() {
                    bail1!(Error::new(
                        ErrorId::InvalidPattern,
                        pattern,
                        format!(
                            "this pattern has {} fields, \
                                but the corresponding {} has {} fields",
                            num_real_fields,
                            value.variant_definition().description_for_error(),
                            fields.len()
                        ),
                        "not enough fields",
                        context.error_level,
                    ));
                }

                Ok(Some(vars))
            } else {
                bail1!(Error::new(
                    ErrorId::TypeMismatch,
                    value_span,
                    format!(
                        "type mismatch: expected enum `{}`, provided enum `{}`",
                        enum_variant.enum_scope, value_type
                    ),
                    "type mismatch",
                    context.error_level,
                ));
            }
        }
        syn::Pat::Struct(pattern) => {
            // TODO: resolve to any pattern, not just enum variants.
            let enum_variant = resolve_path_as_enum_variant(
                context.interpreter,
                context.binding_frames,
                scope_path,
                pattern.qself.as_ref(),
                &pattern.path,
                PathContext::Expression,
                context.error_level,
            )?;
            let Type::Enum(value_type) = value_type else {
                bail1!(unsupported(
                    &pattern,
                    "matching on non-enum",
                    context.error_level
                ));
            };
            if value_type.enum_scope_path() != &enum_variant.enum_scope {
                bail1!(Error::new(
                    ErrorId::TypeMismatch,
                    value_span,
                    format!(
                        "type mismatch: expected enum `{}`, provided enum `{}`",
                        enum_variant.enum_scope, value_type
                    ),
                    "type mismatch",
                    context.error_level,
                ));
            }
            let value = value.try_read(value_span)?;
            if let Some(value) = value.downcast_ref::<EnumValue>() {
                if value.variant_definition().enum_scope_path() != &enum_variant.enum_scope {
                    bail1!(
                        context.error_level,
                        "value stored in type doesn't match value returned by type_()"
                    );
                }
                if value.variant_definition().ident() != &enum_variant.variant {
                    return Ok(None);
                };

                let mut seen_fields = HashMap::new();
                for field_pattern in &pattern.fields {
                    match seen_fields.entry(field_pattern.member.clone()) {
                        hash_map::Entry::Occupied(entry) => {
                            let field_text = match &field_pattern.member {
                                syn::Member::Named(ident) => ident.to_string(),
                                syn::Member::Unnamed(index) => index.index.to_string(),
                            };
                            bail1!(
                                Error::new(
                                    ErrorId::InvalidPattern,
                                    &field_pattern.member,
                                    format!("duplicate field `{}` in pattern", field_text),
                                    "duplicate field",
                                    context.error_level,
                                )
                                .with_detail(entry.get(), "previously used here")
                            );
                        }
                        hash_map::Entry::Vacant(entry) => {
                            entry.insert(field_pattern.member.span().clone().into_owned());
                        }
                    }
                    let field_value = match &field_pattern.member {
                        syn::Member::Named(ident) => {
                            value.fields().as_named().and_then(|v| v.get(ident))
                        }
                        syn::Member::Unnamed(index) => {
                            let index = index
                                .index
                                .cinto_type::<usize>()
                                .context1(context.error_level, "invalid tuple field index")?;
                            value.fields().as_unnamed().and_then(|v| v.get(index))
                        }
                    };
                    let field_value = field_value.ok_or_else(|| {
                        let field_text = match &field_pattern.member {
                            syn::Member::Named(ident) => ident.to_string(),
                            syn::Member::Unnamed(index) => index.index.to_string(),
                        };
                        Error::new(
                            ErrorId::UnresolvedName,
                            pattern,
                            format!(
                                "no field `{}` on {}",
                                field_text,
                                value.variant_definition().description_for_error(),
                            ),
                            "no such field",
                            context.error_level,
                        )
                    })?;

                    match try_match(
                        context.reborrow(),
                        scope_path,
                        field_value,
                        value_span,
                        &field_pattern.pat,
                    )? {
                        Some(new_vars) => vars.extend(new_vars),
                        None => return Ok(None),
                    }
                }

                if seen_fields.len() != value.fields().count() {
                    let missing = match value.fields() {
                        FieldsValueKind::Named(items) => items
                            .keys()
                            .filter(|&ident| {
                                !seen_fields.contains_key(&syn::Member::Named(ident.clone()))
                            })
                            .map(|ident| ident.to_string())
                            .collect(),
                        FieldsValueKind::Unnamed(items) => (0..items.len())
                            .filter(|&index| {
                                !seen_fields.contains_key(&syn::Member::Unnamed(syn::Index {
                                    index: index.saturating_into(),
                                    span: Span::call_site(),
                                }))
                            })
                            .map(|index| index.to_string())
                            .collect(),
                        FieldsValueKind::Unit => Vec::new(),
                    };

                    bail1!(Error::new(
                        ErrorId::MissingField,
                        pattern,
                        format!(
                            "missing {} in pattern for {}",
                            missing_fields_error_text(&missing),
                            value.variant_definition().description_for_error(),
                        ),
                        "missing fields",
                        context.error_level,
                    ));
                }

                Ok(Some(vars))
            } else {
                bail1!(Error::new(
                    ErrorId::TypeMismatch,
                    value_span,
                    format!(
                        "type mismatch: expected enum `{}`, provided enum `{}`",
                        enum_variant.enum_scope, value_type
                    ),
                    "type mismatch",
                    context.error_level,
                ));
            }
        }
        syn::Pat::Ident(pat_ident) => {
            vars.insert(
                LocalBindingIdent::new(pat_ident.ident.clone()),
                value.clone_handle(),
            );
            Ok(Some(vars))
        }
        // syn::Pat::Const(expr_const) => todo!(),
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
        _ => bail1!(unsupported(
            pattern,
            format!("pattern: {pattern:?}"),
            context.error_level
        )),
    }
}
