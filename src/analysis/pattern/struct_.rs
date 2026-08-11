//! Parsing of `syn::Pat::Struct`, i.e. `Foo { .. }`.

use {
    crate::{
        analysis::{
            StructOrVariantDefinition,
            function::FunctionAnalysisContext,
            pattern::{PatternFields, PatternKind, StructOrVariantPattern},
        },
        error::Result,
        name_resolver::{
            PathContext, StructVariantOrUnion, resolve_path_as_struct_variant_or_union,
        },
    },
    syn::spanned::Spanned,
};

pub fn parse_struct_pattern(
    syn_repr: syn::PatStruct,
    context: &mut FunctionAnalysisContext<'_>,
) -> Result<PatternKind> {
    let resolved = resolve_path_as_struct_variant_or_union(
        context.interpreter,
        context.binding_frames,
        &context.scope_path,
        syn_repr.qself.as_ref(),
        &syn_repr.path,
        PathContext::Expression,
        context.error_level,
    )?;
    let definition: StructOrVariantDefinition = match resolved {
        StructVariantOrUnion::Struct(struct_type) => struct_type
            .struct_definition(
                context.interpreter,
                &syn_repr.path.span(),
                context.error_level,
            )?
            .into(),
        StructVariantOrUnion::EnumVariant(variant) => variant
            .item
            .definition(context.interpreter, context.error_level)?
            .into(),
    };

    Ok(PatternKind::StructOrVariant(StructOrVariantPattern {
        fields: PatternFields::from_struct_pattern(syn_repr.clone(), &definition, context)?,
        definition,
        syn_repr: syn_repr.clone().into(),
    }))
}
