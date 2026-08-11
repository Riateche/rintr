//! Parsing of `syn::Pat::Path`, which must resolve to a unit struct/variant or a const.

use crate::{
    analysis::{
        function::FunctionAnalysisContext,
        pattern::{ConstPattern, PatternFields, PatternKind, StructOrVariantPattern},
    },
    bail,
    error::{Error, ErrorId, Result},
    name_resolver::{ValueDefinition, resolve_path_as_value_definition},
};

pub fn parse_path_pattern(
    syn_repr: syn::PatPath,
    context: &mut FunctionAnalysisContext<'_>,
) -> Result<PatternKind> {
    let resolved = resolve_path_as_value_definition(
        context.interpreter,
        context.binding_frames,
        &context.scope_path,
        syn_repr.qself.as_ref(),
        &syn_repr.path,
        false,
        context.error_level,
    )?;
    match resolved {
        ValueDefinition::Local(_) => {
            bail!(
                context.error_level,
                "requested ignoring locals, got local anyway"
            );
        }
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
                    syn_repr: syn_repr.clone().into(),
                }))
            } else {
                bail!(Error::new(
                    ErrorId::InvalidPattern,
                    &syn_repr,
                    format!(
                        "expected unit struct, unit variant or constant, found struct `{}`",
                        definition.ident()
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
                    syn_repr: syn_repr.clone().into(),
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
            syn_repr: syn_repr.clone().into(),
        })),
    }
}
