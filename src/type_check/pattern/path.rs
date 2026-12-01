//! Parsing of `syn::Pat::Path`, which must resolve to a unit struct/variant or a const.

use {
    crate::{
        bail,
        error::{Error, ErrorId, Result, WithErrSpan},
        path_resolver::ValueDefinition,
        type_check::{
            context::AnalysisContext,
            pattern::{ConstPattern, PatternFields, PatternKind, StructOrVariantPattern},
        },
    },
    std::sync::Arc,
    syn::spanned::Spanned,
};

/// What a path written in a pattern names: the pattern itself, or a bound of a range.
pub fn resolve_pattern_path(
    syn_repr: &syn::PatPath,
    context: &mut AnalysisContext<'_>,
) -> Result<ValueDefinition> {
    let (resolution, unknown_factory) = context.resolution();
    let mut resolved = resolution.resolve_path_as_value_definition(
        syn_repr.qself.as_ref(),
        &syn_repr.path,
        unknown_factory,
    )?;
    if let Some(type_params) = resolved.params() {
        let mapping = context.insert_unknowns_mapping(type_params);
        resolved = resolved
            .substitute_params(context.substitution(&mapping))
            .or_err_span(&syn_repr.span())?;
    }
    Ok(resolved)
}

pub fn parse_path_pattern(
    syn_repr: syn::PatPath,
    context: &mut AnalysisContext<'_>,
) -> Result<PatternKind> {
    let resolved = resolve_pattern_path(&syn_repr, context)?;
    match resolved {
        // Functions cannot be used in patterns, but they can shadow another
        // struct/variant/const that would be used otherwise, so we can't ignore them
        // during path resolution.
        ValueDefinition::Function(definition) => bail!(Error::new(
            ErrorId::InvalidPattern,
            &syn_repr,
            format!(
                "expected unit struct, unit variant or constant, found function `{}`",
                definition.ident()
            ),
            "not a valid pattern",
            context.error_level,
        )),
        ValueDefinition::Struct(definition) => {
            if definition.fields().is_unit() {
                Ok(PatternKind::StructOrVariant(StructOrVariantPattern {
                    definition: definition.clone().into(),
                    fields: PatternFields::Unit,
                    syn_repr: Arc::new(syn_repr.clone()).into(),
                }))
            } else {
                bail!(Error::new(
                    ErrorId::InvalidPattern,
                    &syn_repr,
                    format!(
                        "expected unit struct, unit variant or constant, found {}",
                        definition.description_for_error()
                    ),
                    "not a valid pattern",
                    context.error_level,
                ));
            }
        }
        ValueDefinition::Variant(definition) => {
            if definition.fields().is_unit() {
                Ok(PatternKind::StructOrVariant(StructOrVariantPattern {
                    definition: definition.clone().into(),
                    fields: PatternFields::Unit,
                    syn_repr: Arc::new(syn_repr.clone()).into(),
                }))
            } else {
                bail!(Error::new(
                    ErrorId::InvalidPattern,
                    &syn_repr,
                    format!(
                        "expected unit struct, unit variant or constant, found enum variant `{}`",
                        definition.ident()
                    ),
                    "not a valid pattern",
                    context.error_level,
                ));
            }
        }
        ValueDefinition::Const(definition) => Ok(PatternKind::Const(ConstPattern {
            const_definition: definition.clone(),
            syn_repr: Arc::new(syn_repr.clone()).into(),
            value: None,
        })),
        ValueDefinition::Static(definition) => bail!(Error::new(
            ErrorId::InvalidPattern,
            &syn_repr,
            format!(
                "expected unit struct, unit variant or constant, found static `{}`",
                definition.ident()
            ),
            "not a valid pattern",
            context.error_level,
        )),
        ValueDefinition::ConstParameter(_) => bail!(Error::new(
            ErrorId::InvalidPattern,
            &syn_repr,
            "const parameters cannot be referenced in patterns",
            "can't be used in patterns",
            context.error_level
        )),
    }
}
