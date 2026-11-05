//! Parsing of `syn::Pat::TupleStruct`, i.e. `Foo(..)`.

use {
    crate::{
        bail,
        definitions::StructOrVariantDefinition,
        error::{Error, ErrorId, Result, WithErrSpan},
        path_resolver::ValueDefinition,
        type_check::{
            context::AnalysisContext,
            pattern::{PatternFields, PatternKind, StructOrVariantPattern},
        },
    },
    std::sync::Arc,
    syn::spanned::Spanned,
};

pub fn parse_tuple_struct_pattern(
    syn_repr: syn::PatTupleStruct,
    context: &mut AnalysisContext<'_>,
) -> Result<PatternKind> {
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
    let definition: StructOrVariantDefinition = match resolved {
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
        ValueDefinition::Static(definition) => bail!(Error::new(
            ErrorId::ExpectedTupleStructOrVariant,
            &syn_repr,
            format!(
                "expected tuple struct or tuple variant, found static `{}`",
                definition.ident()
            ),
            "not a valid pattern",
            context.error_level,
        )),
        ValueDefinition::ConstParameter(param) => bail!(Error::new(
            ErrorId::ExpectedTupleStructOrVariant,
            &syn_repr,
            format!(
                "expected tuple struct or tuple variant, found {}",
                param.description_for_error()
            ),
            "not a valid pattern",
            context.error_level,
        )),
    };
    Ok(PatternKind::StructOrVariant(StructOrVariantPattern {
        syn_repr: Arc::new(syn_repr.clone()).into(),
        fields: PatternFields::from_tuple_struct_pattern(Arc::new(syn_repr), &definition, context)?,
        definition: definition.into(),
    }))
}
