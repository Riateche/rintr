//! Argument-position `impl Trait`.
//!
//! `fn f(x: impl Trait)` declares a generic parameter that the caller cannot name; in every
//! other respect it is an ordinary parameter of `f`: `fn f<T>(x: T)`.
//!
//! During scope initialization, we add implicit generic parameters to the function's scope.
//! [`FunctionDefinition::parse`](super::FunctionDefinition::parse)
//! then does the rewriting: each `impl Trait` becomes the parameter that stands for it. The
//! bounds it was written with become requirements on that parameter, which
//! [`impl_trait_bounds`] reads as a part of the bounds of the function's scope. All of them
//! walk the signature the same way, through [`replace_impl_trait`], so the parameter an
//! argument type is rewritten to is always the one whose bounds were parsed for it.
//!
//! Return position is a different feature (an opaque type) and is not supported yet.

use {
    crate::{
        ScopePath,
        definitions::{Bound, Bounds, Knowns, Parameter, parse_requirements},
        error::{Context, ErrorLevel, Result},
        packages::Definitions,
        type_::{Type, TypeParameter},
    },
    proc_macro2::Span,
    std::borrow::Cow,
    syn::Ident,
};

/// The name of the parameter the `index`-th `impl Trait` of a signature declares.
///
/// Unreachable from source in practice: nothing in the standard library declares a
/// parameter by this name, and a caller must not be able to name this one.
pub fn impl_trait_param_ident(index: usize, span: Span) -> Ident {
    Ident::new(&format!("__ImplTrait{index}"), span)
}

/// Whether `ident` is the name of a parameter that an `impl Trait` argument declares.
pub fn is_impl_trait_param(ident: &Ident) -> bool {
    ident.to_string().starts_with("__ImplTrait")
}

/// The generic parameters the `impl Trait` arguments of `signature` declare.
///
/// Called during scope initialization, alongside the parameters written in the angle
/// brackets.
pub fn impl_trait_params(fn_scope_path: &ScopePath, signature: &syn::Signature) -> Vec<Parameter> {
    impl_trait_arguments(signature)
        .iter()
        .enumerate()
        .map(|(index, impl_trait)| {
            let span = impl_trait.impl_token.span.clone();
            TypeParameter::new(
                fn_scope_path.clone(),
                impl_trait_param_ident(index, span),
                None,
                false,
            )
            .into()
        })
        .collect()
}

/// The bounds the `impl Trait` arguments of `signature` are written with, as requirements
/// on the parameters they declare.
///
/// They are resolved under `bounds`, the ones the signature declares in its generics --
/// exactly as a bound written in the generic parameter list is. `knowns` are the bounds of
/// the items around the function.
pub fn impl_trait_bounds(
    context: Definitions<'_>,
    fn_scope_path: &ScopePath,
    knowns: &Knowns,
    bounds: &Bounds,
    signature: &syn::Signature,
    error_level: ErrorLevel,
) -> Result<Vec<Bound>> {
    let impl_traits = impl_trait_arguments(signature);
    if impl_traits.is_empty() {
        return Ok(Vec::new());
    }
    let knowns = bounds
        .clone()
        .with_item_bounds(context, knowns, error_level)
        .to_knowns_with(knowns);
    let scope = context.item_graph.scope(fn_scope_path)?;
    let mut output = Vec::new();
    for (index, impl_trait) in impl_traits.iter().enumerate() {
        let span = impl_trait.impl_token.span.clone();
        let param = scope
            .find_type_param(&impl_trait_param_ident(index, span))
            .context(
                error_level,
                "`impl Trait` parameter was not declared during scope initialization",
            )?
            .clone();
        output.extend(parse_requirements(
            context,
            fn_scope_path,
            &knowns,
            &Type::Parameter(param),
            &impl_trait.bounds,
            error_level,
        )?);
    }
    Ok(output)
}

/// Every argument-position `impl Trait` in `signature`, in the order they are numbered.
fn impl_trait_arguments(signature: &syn::Signature) -> Vec<syn::TypeImplTrait> {
    let mut output = Vec::new();
    for input in &signature.inputs {
        // A receiver is `self`, `&self` or `&mut self`; `impl Trait` is not among the types
        // it can be written with.
        if let syn::FnArg::Typed(input) = input {
            replace_impl_trait(&input.ty, &mut output);
        }
    }
    output
}

/// `type_` with every `impl Trait` inside it replaced by the parameter that stands for it,
/// each one appended to `found`.
///
/// Numbering continues from what `found` already holds, so passing the same vector along the
/// arguments of a signature numbers them as [`impl_trait_params`] does. The type is borrowed
/// unchanged when it holds no `impl Trait`, which is every argument of most functions.
pub fn replace_impl_trait<'a>(
    type_: &'a syn::Type,
    found: &mut Vec<syn::TypeImplTrait>,
) -> Cow<'a, syn::Type> {
    if !contains_impl_trait(type_) {
        return Cow::Borrowed(type_);
    }
    let mut type_ = type_.clone();
    replace_in_place(&mut type_, found);
    Cow::Owned(type_)
}

fn replace_in_place(type_: &mut syn::Type, found: &mut Vec<syn::TypeImplTrait>) {
    match type_ {
        syn::Type::ImplTrait(impl_trait) => {
            let ident = impl_trait_param_ident(found.len(), impl_trait.impl_token.span.clone());
            found.push(impl_trait.clone());
            *type_ = syn::Type::Path(syn::TypePath {
                attrs: Vec::new(),
                qself: None,
                path: ident.into(),
            });
        }
        syn::Type::Array(type_) => replace_in_place(&mut type_.elem, found),
        syn::Type::Group(type_) => replace_in_place(&mut type_.elem, found),
        syn::Type::Paren(type_) => replace_in_place(&mut type_.elem, found),
        syn::Type::Pattern(type_) => replace_in_place(&mut type_.ty, found),
        syn::Type::Ptr(type_) => replace_in_place(&mut type_.elem, found),
        syn::Type::Reference(type_) => replace_in_place(&mut type_.elem, found),
        syn::Type::Slice(type_) => replace_in_place(&mut type_.elem, found),
        syn::Type::Tuple(type_) => {
            for element in &mut type_.elems {
                replace_in_place(element, found);
            }
        }
        syn::Type::Path(type_) => {
            if let Some(qself) = &mut type_.qself {
                replace_in_place(&mut qself.ty, found);
            }
            for segment in &mut type_.path.segments {
                for argument in generic_arguments_mut(&mut segment.arguments) {
                    replace_in_place(argument, found);
                }
            }
        }
        // `contains_impl_trait` agrees that the rest cannot hold one.
        _ => {}
    }
}

/// Whether `type_` holds an `impl Trait` anywhere inside it.
///
/// Separate from the rewrite so that a type without one is not cloned.
fn contains_impl_trait(type_: &syn::Type) -> bool {
    match type_ {
        syn::Type::ImplTrait(_) => true,
        syn::Type::Array(type_) => contains_impl_trait(&type_.elem),
        syn::Type::Group(type_) => contains_impl_trait(&type_.elem),
        syn::Type::Paren(type_) => contains_impl_trait(&type_.elem),
        syn::Type::Pattern(type_) => contains_impl_trait(&type_.ty),
        syn::Type::Ptr(type_) => contains_impl_trait(&type_.elem),
        syn::Type::Reference(type_) => contains_impl_trait(&type_.elem),
        syn::Type::Slice(type_) => contains_impl_trait(&type_.elem),
        syn::Type::Tuple(type_) => type_.elems.iter().any(contains_impl_trait),
        syn::Type::Path(type_) => {
            type_
                .qself
                .as_ref()
                .is_some_and(|qself| contains_impl_trait(&qself.ty))
                || type_
                    .path
                    .segments
                    .iter()
                    .any(|segment| match &segment.arguments {
                        syn::PathArguments::None => false,
                        syn::PathArguments::AngleBracketed(arguments) => {
                            arguments.args.iter().any(|argument| match argument {
                                syn::GenericArgument::Type(type_) => contains_impl_trait(type_),
                                syn::GenericArgument::AssocType(assoc) => {
                                    contains_impl_trait(&assoc.ty)
                                }
                                _ => false,
                            })
                        }
                        syn::PathArguments::Parenthesized(arguments) => arguments
                            .inputs
                            .iter()
                            .any(|argument| contains_impl_trait(&argument.ty)),
                    })
        }
        // `impl Trait` cannot appear in the remaining positions: not in the signature of a
        // `fn` pointer, not in the bounds of a `dyn Trait`, and not in a macro that has yet
        // to be expanded.
        _ => false,
    }
}

/// The types written as generic arguments of one path segment.
fn generic_arguments_mut(
    arguments: &mut syn::PathArguments,
) -> impl Iterator<Item = &mut syn::Type> {
    let (angle_bracketed, parenthesized) = match arguments {
        syn::PathArguments::None => (None, None),
        syn::PathArguments::AngleBracketed(arguments) => (Some(&mut arguments.args), None),
        syn::PathArguments::Parenthesized(arguments) => (None, Some(&mut arguments.inputs)),
    };
    angle_bracketed
        .into_iter()
        .flatten()
        .filter_map(|argument| match argument {
            syn::GenericArgument::Type(type_) => Some(type_),
            syn::GenericArgument::AssocType(assoc) => Some(&mut assoc.ty),
            _ => None,
        })
        .chain(
            parenthesized
                .into_iter()
                .flatten()
                .map(|argument| &mut argument.ty),
        )
}
