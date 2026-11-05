//! Parsing of `syn::Pat::Ident`, which is a new binding unless the ident resolves
//! to a unit struct/variant or a const.

use {
    crate::{
        bail,
        definitions::StructVariantOrUnionDefinition,
        error::{Error, ErrorId, Result, WithErrSpan},
        path_resolver::ValueDefinition,
        type_check::{
            context::AnalysisContext,
            pattern::{
                ConstPattern, NewBindingPattern, Pattern, PatternFields, PatternKind,
                StructOrVariantPattern,
            },
        },
    },
    std::sync::Arc,
    syn::spanned::Spanned,
};

pub fn parse_ident_pattern(
    syn_repr: syn::PatIdent,
    context: &mut AnalysisContext<'_>,
) -> Result<PatternKind> {
    let fake_path = syn::Path {
        leading_colon: None,
        segments: [syn::PathSegment {
            ident: syn_repr.ident.clone(),
            arguments: syn::PathArguments::None,
        }]
        .into_iter()
        .collect(),
    };
    let (resolution, unknown_factory) = context.resolution();
    let mut resolved =
        resolution.resolve_path_as_value_definition(None, &fake_path, unknown_factory);
    if let Ok(resolved) = &mut resolved {
        if let Some(type_params) = resolved.params() {
            let mapping = context.insert_unknowns_mapping(type_params);
            *resolved = resolved
                .substitute_params(context.substitution(&mapping))
                .or_err_span(&syn_repr.span())?;
        }
    }
    let kind: Option<PatternKind> = match resolved {
        Err(_) => None,
        // Functions cannot be used in patterns, but they can shadow another
        // struct/variant/const that would be used otherwise, so we can't ignore them
        // during path resolution.
        Ok(ValueDefinition::Function(_)) => None,
        Ok(ValueDefinition::Struct(definition)) => {
            if definition.fields().is_unit() {
                Some(PatternKind::StructOrVariant(StructOrVariantPattern {
                    definition: definition.clone().into(),
                    fields: PatternFields::Unit,
                    syn_repr: Arc::new(syn_repr.clone()).into(),
                }))
            } else {
                None
            }
        }
        Ok(ValueDefinition::Variant(definition)) => {
            if definition.fields().is_unit() {
                Some(PatternKind::StructOrVariant(StructOrVariantPattern {
                    definition: definition.clone().into(),
                    fields: PatternFields::Unit,
                    syn_repr: Arc::new(syn_repr.clone()).into(),
                }))
            } else {
                None
            }
        }
        Ok(ValueDefinition::Const(definition)) => Some(PatternKind::Const(ConstPattern {
            const_definition: definition.clone(),
            syn_repr: Arc::new(syn_repr.clone()).into(),
            value: None,
        })),
        Ok(ValueDefinition::Static(definition)) => bail!(Error::new(
            ErrorId::InvalidPattern,
            &syn_repr.ident,
            format!(
                "match bindings cannot shadow statics, found static `{}`",
                definition.ident()
            ),
            "cannot be named the same as a static",
            context.error_level
        )),
        Ok(ValueDefinition::ConstParameter(_)) => bail!(Error::new(
            ErrorId::InvalidPattern,
            &syn_repr.ident,
            "const parameters cannot be referenced in patterns",
            "can't be used in patterns",
            context.error_level
        )),
    };
    let new_binding_is_forced =
        syn_repr.by_ref.is_some() || syn_repr.mutability.is_some() || syn_repr.subpat.is_some();
    if let Some(kind) = &kind
        && new_binding_is_forced
    {
        let item_text = match kind {
            PatternKind::StructOrVariant(pattern) => match &pattern.definition {
                StructVariantOrUnionDefinition::Struct(_) => "unit structs",
                StructVariantOrUnionDefinition::Variant(_) => "unit variants",
                // Unreachable: an ident pattern resolves through the value namespace, which
                // a union never enters.
                StructVariantOrUnionDefinition::Union(_) => "unions",
            },
            PatternKind::Const(_) => "consts",
            _ => unreachable!(),
        };
        bail!(Error::new(
            ErrorId::InvalidPattern,
            &syn_repr.ident,
            format!("patterns cannot shadow {item_text}"),
            "name conflict",
            context.error_level
        ));
    }
    if let Some(kind) = kind {
        Ok(kind)
    } else {
        let local_id = context.create_local(syn_repr.ident.clone())?;
        let subpattern = syn_repr
            .subpat
            .as_ref()
            .map(|(_at, pattern)| Pattern::new((**pattern).clone(), context))
            .transpose()?
            .map(Box::new);
        Ok(PatternKind::NewBinding(NewBindingPattern::new(
            local_id,
            subpattern,
            Arc::new(syn_repr),
        )))
    }
}
