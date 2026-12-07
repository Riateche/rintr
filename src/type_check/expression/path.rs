use {
    crate::{
        bail,
        definitions::FieldsDefinitionKind,
        error::{Context, Error, ErrorId, Result, WithErrSpan},
        path_resolver::{PathContext, ValueDefinition},
        type_::{TypeParseContext, syn_type_to_type},
        type_check::{
            context::AnalysisContext,
            expression::{
                ConstExpression, ExpressionKind, FunctionPointerExpression,
                LocalBindingValueExpression, StaticExpression, UnitStructOrVariantValueExpression,
                const_parameter::ConstParameterExpression,
            },
        },
    },
    proc_macro2::Span,
    std::sync::Arc,
    syn::spanned::Spanned,
};

pub fn parse_path_expression(
    span: &Span,
    syn_repr: &Arc<syn::ExprPath>,
    context: &mut AnalysisContext<'_>,
) -> Result<ExpressionKind> {
    // First, check if it matches a local variable.
    if syn_repr.qself.is_none()
        && syn_repr.path.segments.len() == 1
        && syn_repr.path.segments[0].arguments.is_none()
    {
        let segment = &syn_repr.path.segments[0];
        let ident = &segment.ident;

        // Start searching from the most recent frame.
        let mut frames = context.binding_frames.iter().rev();
        let binding = loop {
            let Some(frame) = frames.next() else {
                break None;
            };
            // Start searching from the most recent binding
            // (it matters for shadowed bindings).
            if let Some(binding) = frame.bindings().iter().rev().find(|b| b.ident() == ident) {
                break Some(binding);
            }
            if !frame.kind().is_transparent() {
                break None;
            }
        };
        if let Some(binding) = binding {
            return Ok(LocalBindingValueExpression {
                local_id: binding.ident().clone(),
                span: span.clone(),
            }
            .into());
        }
    }

    let (resolution, unknown_factory) = context.resolution();
    let (resolved, written) = resolution.resolve_path_as_written_value(
        syn_repr.qself.as_ref(),
        &syn_repr.path,
        unknown_factory,
    )?;
    let kind: ExpressionKind = match resolved {
        ValueDefinition::Function(definition) => {
            let mut mapping = context.insert_unknowns_mapping(definition.params());
            if let Some(generics) = definition.impl_or_trait_params() {
                mapping.add_from(context.insert_unknowns_mapping(generics));
            }
            let definition = definition
                .substitute_params(context.substitution(&mapping))
                .or_err_span(span)?;
            FunctionPointerExpression {
                written,
                ..FunctionPointerExpression::new(definition, span)
            }
            .into()
        }
        ValueDefinition::Struct(definition) => {
            let mapping = context.insert_unknowns_mapping(definition.params());
            let definition = definition
                .substitute_params(context.substitution(&mapping))
                .or_err_span(span)?;

            match definition.fields() {
                FieldsDefinitionKind::Named(_) => bail!(Error::new(
                    ErrorId::ExpectedValue,
                    &syn_repr.span(),
                    format!(
                        "expected value, provided {}",
                        definition.description_for_error()
                    ),
                    "not a value",
                    context.error_level
                )),
                FieldsDefinitionKind::Unnamed(_) => {
                    let definition = definition
                        .as_function()
                        .context(context.error_level, "expected function")?;
                    FunctionPointerExpression::new(definition, span).into()
                }
                FieldsDefinitionKind::Unit => UnitStructOrVariantValueExpression {
                    definition: definition.into(),
                    span: span.clone(),
                }
                .into(),
            }
        }
        ValueDefinition::Variant(definition) => {
            let mapping = context.insert_unknowns_mapping(definition.enum_().params());
            let definition = definition
                .substitute_params(context.substitution(&mapping))
                .or_err_span(span)?;

            match definition.fields() {
                FieldsDefinitionKind::Named(_) => bail!(
                    context.error_level,
                    "expected tuple variant or unit variant"
                ),
                FieldsDefinitionKind::Unnamed(_) => {
                    let definition = definition
                        .as_function()
                        .context(context.error_level, "expected function")?;
                    FunctionPointerExpression::new(definition, span).into()
                }
                FieldsDefinitionKind::Unit => UnitStructOrVariantValueExpression {
                    definition: definition.into(),
                    span: span.clone(),
                }
                .into(),
            }
        }
        ValueDefinition::Const(mut definition) => {
            if let Some(params) = definition.impl_or_trait_params() {
                let mapping = context.insert_unknowns_mapping(params);
                definition = definition
                    .substitute_params(context.substitution(&mapping))
                    .or_err_span(span)?;
            }

            ConstExpression::new(definition, span).into()
        }
        ValueDefinition::Static(definition) => StaticExpression::new(definition, span).into(),
        ValueDefinition::ConstParameter(param) => {
            let type_ = syn_type_to_type(
                context.definitions,
                param.declaration_scope_path(),
                param.type_(),
                PathContext::Regular,
                context.knowns,
                &mut TypeParseContext::with_unknowns(context.unknown_factory),
                context.error_level,
            )?;
            ConstParameterExpression::new(param, type_, span).into()
        }
    };
    Ok(kind)
}
