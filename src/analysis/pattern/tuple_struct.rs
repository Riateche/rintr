//! Parsing of `syn::Pat::TupleStruct`, i.e. `Foo(..)`.

use crate::{
    analysis::{
        StructOrVariantDefinition,
        function::FunctionAnalysisContext,
        pattern::{PatternFields, PatternKind, StructOrVariantPattern},
    },
    bail,
    error::{Error, ErrorId, Result},
    name_resolver::{ValueDefinition, resolve_path_as_value_definition},
};

pub fn parse_tuple_struct_pattern(
    syn_repr: syn::PatTupleStruct,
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
    let definition: StructOrVariantDefinition = match resolved {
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
            ErrorId::ExpectedTupleStructOrVariant,
            &syn_repr,
            format!(
                "expected tuple struct or tuple variant, found function `{}`",
                definition.ident()
            ),
            "not a valid pattern",
            context.error_level,
        )),
        ValueDefinition::Struct(definition) => definition.into(),
        ValueDefinition::Variant(definition) => definition.into(),
        ValueDefinition::Const(definition) => bail!(Error::new(
            ErrorId::ExpectedTupleStructOrVariant,
            &syn_repr,
            format!(
                "expected tuple struct or tuple variant, found constant `{}`",
                definition.ident()
            ),
            "not a valid pattern",
            context.error_level,
        )),
    };
    Ok(PatternKind::StructOrVariant(StructOrVariantPattern {
        syn_repr: syn_repr.clone().into(),
        fields: PatternFields::from_tuple_struct_pattern(syn_repr, &definition, context)?,
        definition,
    }))
}
