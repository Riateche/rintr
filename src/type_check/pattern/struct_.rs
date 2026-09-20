//! Parsing of `syn::Pat::Struct`, i.e. `Foo { .. }`.

use {
    crate::{
        error::Result,
        path_resolver::PathContext,
        type_check::{
            context::AnalysisContext,
            pattern::{PatternFields, PatternKind, StructOrVariantPattern},
        },
    },
    std::sync::Arc,
};

pub fn parse_struct_pattern(
    syn_repr: syn::PatStruct,
    context: &mut AnalysisContext<'_>,
) -> Result<PatternKind> {
    let (resolution, unknown_factory) = context.resolution();
    let definition = resolution.resolve_path_as_struct_variant_or_union(
        syn_repr.qself.as_ref(),
        &syn_repr.path,
        PathContext::Regular,
        unknown_factory,
    )?;

    Ok(PatternKind::StructOrVariant(StructOrVariantPattern {
        fields: PatternFields::from_struct_pattern(
            Arc::new(syn_repr.clone()),
            &definition,
            context,
        )?,
        definition,
        syn_repr: Arc::new(syn_repr.clone()).into(),
    }))
}
