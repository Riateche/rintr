use {
    crate::{
        analysis::{
            context::AnalysisContext,
            expression::{
                ConstExpression, ExpressionKind, FunctionPointerExpression,
                LocalBindingValueExpression, UnitStructOrVariantValueExpression,
            },
        },
        bail,
        definitions::FieldsDefinitionKind,
        error::{Context, Error, ErrorId, Result},
        name_resolver::{ValueDefinition, resolve_path_as_value_definition},
    },
    quote::ToTokens,
    syn::spanned::Spanned,
};

pub fn parse_path_expression(
    syn_repr: syn::ExprPath,
    context: &mut AnalysisContext<'_>,
) -> Result<ExpressionKind> {
    let resolved = resolve_path_as_value_definition(
        context.interpreter,
        context.binding_frames,
        &context.scope_path,
        syn_repr.qself.as_ref(),
        &syn_repr.path,
        true,
        context.error_level,
    )?;
    let kind: ExpressionKind = match resolved {
        ValueDefinition::Local(ident) => LocalBindingValueExpression {
            binding_ident: ident,
            syn_repr,
        }
        .into(),
        ValueDefinition::Function(definition) => {
            let mut mapping = context.insert_unknowns_mapping(definition.generics());
            if let Some(generics) = definition.impl_or_trait_generics() {
                mapping.extend(context.insert_unknowns_mapping(generics));
            }
            let definition = definition.substitute_params(
                context.interpreter,
                &syn_repr.span(),
                &mapping,
                context.error_level,
            )?;
            FunctionPointerExpression::new(definition, syn_repr).into()
        }
        ValueDefinition::Struct(definition) => {
            let mapping = context.insert_unknowns_mapping(definition.type_params());
            let definition = definition.substitute_params(
                context.interpreter,
                &syn_repr.span(),
                &mapping,
                context.error_level,
            )?;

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
                    FunctionPointerExpression::new(definition, syn_repr).into()
                }
                FieldsDefinitionKind::Unit => UnitStructOrVariantValueExpression {
                    definition: definition.into(),
                    syn_repr,
                }
                .into(),
            }
        }
        ValueDefinition::Variant(definition) => {
            let mapping = context.insert_unknowns_mapping(definition.enum_().type_params());
            let definition = definition.substitute_params(
                context.interpreter,
                &syn_repr.span(),
                &mapping,
                context.error_level,
            )?;

            match definition.fields() {
                FieldsDefinitionKind::Named(_) => bail!(
                    context.error_level,
                    "expected tuple variant or unit variant"
                ),
                FieldsDefinitionKind::Unnamed(_) => {
                    let definition = definition
                        .as_function()
                        .context(context.error_level, "expected function")?;
                    FunctionPointerExpression::new(definition, syn_repr).into()
                }
                FieldsDefinitionKind::Unit => UnitStructOrVariantValueExpression {
                    definition: definition.into(),
                    syn_repr,
                }
                .into(),
            }
        }
        ValueDefinition::Const(mut definition) => {
            if let Some(params) = definition.impl_or_trait_params() {
                let mapping = context.insert_unknowns_mapping(params);
                definition = definition.substitute_params(
                    context.interpreter,
                    &syn_repr.span(),
                    &mapping,
                    context.error_level,
                )?;
            }

            ConstExpression::new(definition, syn_repr).into()
        }
    };
    Ok(kind)
}
