//! `#[derive(..)]`: the impls the compiler writes for an item.
//!
//! Only `Debug` is derived so far; the other traits are left unimplemented. What is
//! generated is what `rustc` generates, so that a derived impl reads the same here as in
//! the bundled `core`, which arrives with its derives already expanded.

use {
    crate::{Context, Error, ErrorId, ErrorLevel, Result, bail},
    proc_macro2::{Span, TokenStream},
    quote::{format_ident, quote_spanned},
    syn::{Token, punctuated::Punctuated},
};

/// The most fields `Formatter` has a `debug_*_fieldN_finish` helper for. Above that the
/// fields are handed over as a slice.
const MAX_FIELDS_BY_ARGUMENT: usize = 5;

/// Place the impls derived for each of `items` right after it.
pub fn expand_derives_in_items(items: &mut Vec<syn::Item>) -> Result<()> {
    let mut index = 0;
    while index < items.len() {
        let derived = derived_impls(&items[index])?;
        let count = derived.len();
        items.splice(index + 1..index + 1, derived);
        index += count + 1;
    }
    Ok(())
}

/// Place the impls derived for each item among `statements` right after it.
pub fn expand_derives_in_statements(statements: &mut Vec<syn::Stmt>) -> Result<()> {
    let mut index = 0;
    while index < statements.len() {
        let derived = match &statements[index] {
            syn::Stmt::Item(item) => derived_impls(item)?,
            _ => Vec::new(),
        };
        let count = derived.len();
        statements.splice(
            index + 1..index + 1,
            derived.into_iter().map(syn::Stmt::Item),
        );
        index += count + 1;
    }
    Ok(())
}

/// The impls the `#[derive]`s on `item` ask for.
fn derived_impls(item: &syn::Item) -> Result<Vec<syn::Item>> {
    let attrs = match item {
        syn::Item::Struct(item) => &item.attrs,
        syn::Item::Enum(item) => &item.attrs,
        syn::Item::Union(item) => &item.attrs,
        _ => return Ok(Vec::new()),
    };
    let mut impls = Vec::new();
    for attr in attrs {
        if !attr.path().is_ident("derive") {
            continue;
        }
        let traits = attr
            .parse_args_with(Punctuated::<syn::Path, Token![,]>::parse_terminated)
            .map_err(|error| {
                Error::new(
                    ErrorId::SyntaxError,
                    attr,
                    format!("malformed `derive` attribute: {error}"),
                    "invalid syntax",
                    ErrorLevel::Detailed,
                )
            })?;
        for trait_ in &traits {
            // TODO: stricter check for macro paths.
            let Some(name) = trait_.segments.last() else {
                continue;
            };
            if name.ident == "Debug" {
                let tokens = derive_debug(item, &name.ident)?;
                let impl_ = syn::parse2(tokens).context(
                    ErrorLevel::Detailed,
                    "failed to parse the impl derived for `Debug`",
                )?;
                impls.push(impl_);
            }
        }
    }
    Ok(impls)
}

/// `impl Debug`, as `#[derive(Debug)]` writes it. `trait_` is the `Debug` of the attribute.
fn derive_debug(item: &syn::Item, trait_: &syn::Ident) -> Result<TokenStream> {
    let span: Span = trait_.span().clone();
    let (ident, generics, body) = match item {
        syn::Item::Struct(item) => {
            let name = name_of(&item.ident, &span);
            let body = match &item.fields {
                syn::Fields::Named(fields) => {
                    let names = field_names(fields, &span);
                    let values = fields.named.iter().map(|field| {
                        let ident = &field.ident;
                        quote_spanned! { span => &self.#ident }
                    });
                    debug_struct(&name, &names, values.collect(), &span)
                }
                syn::Fields::Unnamed(fields) => {
                    let values = (0..fields.unnamed.len()).map(|index| {
                        let index = syn::Index {
                            index: index as u32,
                            span: span.clone(),
                        };
                        quote_spanned! { span => &self.#index }
                    });
                    debug_tuple(&name, values.collect(), &span)
                }
                syn::Fields::Unit => write_name(&name, &span),
            };
            (&item.ident, &item.generics, body)
        }
        syn::Item::Enum(item) => {
            let enum_ident = &item.ident;
            let arms = item.variants.iter().map(|variant| {
                let variant_ident = &variant.ident;
                let name = name_of(variant_ident, &span);
                // A field is bound by reference.
                let bindings: Vec<syn::Ident> = (0..variant.fields.len())
                    .map(|index| format_ident!("__self_{index}", span = span.clone()))
                    .collect();
                let values = bindings
                    .iter()
                    .map(|binding| quote_spanned! { span => #binding })
                    .collect();
                match &variant.fields {
                    syn::Fields::Named(fields) => {
                        let idents = fields.named.iter().map(|field| &field.ident);
                        let names = field_names(fields, &span);
                        let body = debug_struct(&name, &names, values, &span);
                        quote_spanned! { span =>
                            #enum_ident::#variant_ident { #(#idents: #bindings),* } => #body,
                        }
                    }
                    syn::Fields::Unnamed(_) => {
                        let body = debug_tuple(&name, values, &span);
                        quote_spanned! { span =>
                            #enum_ident::#variant_ident(#(#bindings),*) => #body,
                        }
                    }
                    syn::Fields::Unit => {
                        let body = write_name(&name, &span);
                        quote_spanned! { span =>
                            #enum_ident::#variant_ident => #body,
                        }
                    }
                }
            });
            let body = if item.variants.is_empty() {
                quote_spanned! { span => match *self {} }
            } else {
                quote_spanned! { span => match self { #(#arms)* } }
            };
            (&item.ident, &item.generics, body)
        }
        syn::Item::Union(_) => bail!(Error::new(
            ErrorId::Unsupported,
            trait_,
            "`Debug` cannot be derived for unions",
            "cannot be derived for a union",
            ErrorLevel::Detailed,
        )),
        _ => bail!(ErrorLevel::Detailed, "`derive` on an unexpected item"),
    };

    let mut generics = generics.clone();
    let mut projections = Vec::new();
    {
        let params: Vec<&syn::Ident> = generics.type_params().map(|param| &param.ident).collect();
        for type_ in field_types(item) {
            collect_projections(type_, &params, &mut projections);
        }
    }
    // Every type parameter has to be `Debug` itself, and so does every associated type of
    // one that a field is made of: the bound on the parameter says nothing about those.
    for param in generics.type_params_mut() {
        param
            .bounds
            .push(syn::parse_quote_spanned! { span => ::core::fmt::Debug });
    }
    if !projections.is_empty() {
        let where_clause = generics.make_where_clause();
        for projection in projections {
            where_clause
                .predicates
                .push(syn::parse_quote_spanned! { span => #projection: ::core::fmt::Debug });
        }
    }
    let (impl_generics, type_generics, where_clause) = generics.split_for_impl();

    Ok(quote_spanned! { span =>
        #[automatically_derived]
        impl #impl_generics ::core::fmt::Debug for #ident #type_generics #where_clause {
            #[inline]
            fn fmt(&self, f: &mut ::core::fmt::Formatter) -> ::core::fmt::Result {
                #body
            }
        }
    })
}

/// The name a struct, a variant or a field is printed with: without the `r#` of a raw
/// identifier.
fn name_of(ident: &syn::Ident, span: &Span) -> syn::LitStr {
    let name = ident.to_string();
    let name = name.strip_prefix("r#").unwrap_or(&name);
    syn::LitStr::new(name, span.clone())
}

fn field_names(fields: &syn::FieldsNamed, span: &Span) -> Vec<syn::LitStr> {
    fields
        .named
        .iter()
        .filter_map(|field| field.ident.as_ref())
        .map(|ident| name_of(ident, span))
        .collect()
}

/// Print a struct or a variant that has no fields.
fn write_name(name: &syn::LitStr, span: &Span) -> TokenStream {
    quote_spanned! { span.clone() => ::core::fmt::Formatter::write_str(f, #name) }
}

/// The last field is passed as a reference to its reference: it may be unsized, and only
/// a sized value becomes a `&dyn Debug`.
fn reference_last(mut values: Vec<TokenStream>, span: &Span) -> Vec<TokenStream> {
    if let Some(last) = values.pop() {
        values.push(quote_spanned! { span.clone() => &#last });
    }
    values
}

/// The elements of the slice of fields that is handed over when there are too many to
/// pass one by one.
///
/// `rustc` binds the slice with a `let` that says its type. A temporary borrowed in a `let`
/// does not outlive the statement here, so the slice is written where it is passed, and
/// each element says what it is instead.
fn as_trait_objects(values: Vec<TokenStream>, span: &Span) -> Vec<TokenStream> {
    values
        .into_iter()
        .map(|value| quote_spanned! { span.clone() => #value as &dyn ::core::fmt::Debug })
        .collect()
}

/// Print `Name { a: .., b: .. }`. `values` are references to the fields.
fn debug_struct(
    name: &syn::LitStr,
    names: &[syn::LitStr],
    values: Vec<TokenStream>,
    span: &Span,
) -> TokenStream {
    let span = span.clone();
    if values.is_empty() {
        return write_name(name, &span);
    }
    let count = values.len();
    let values = reference_last(values, &span);
    if count <= MAX_FIELDS_BY_ARGUMENT {
        let method = format_ident!("debug_struct_field{count}_finish", span = span.clone());
        quote_spanned! { span =>
            ::core::fmt::Formatter::#method(f, #name, #(#names, #values),*)
        }
    } else {
        let values = as_trait_objects(values, &span);
        quote_spanned! { span =>
            ::core::fmt::Formatter::debug_struct_fields_finish(
                f,
                #name,
                &[#(#names),*],
                &[#(#values),*],
            )
        }
    }
}

/// Print `Name(.., ..)`. `values` are references to the fields.
fn debug_tuple(name: &syn::LitStr, values: Vec<TokenStream>, span: &Span) -> TokenStream {
    let span = span.clone();
    if values.is_empty() {
        return write_name(name, &span);
    }
    let count = values.len();
    let values = reference_last(values, &span);
    if count <= MAX_FIELDS_BY_ARGUMENT {
        let method = format_ident!("debug_tuple_field{count}_finish", span = span.clone());
        quote_spanned! { span =>
            ::core::fmt::Formatter::#method(f, #name, #(#values),*)
        }
    } else {
        let values = as_trait_objects(values, &span);
        quote_spanned! { span =>
            ::core::fmt::Formatter::debug_tuple_fields_finish(f, #name, &[#(#values),*])
        }
    }
}

/// The types of all fields of a struct or of the variants of an enum.
fn field_types(item: &syn::Item) -> Vec<&syn::Type> {
    match item {
        syn::Item::Struct(item) => item.fields.iter().map(|field| &field.ty).collect(),
        syn::Item::Enum(item) => item
            .variants
            .iter()
            .flat_map(|variant| variant.fields.iter().map(|field| &field.ty))
            .collect(),
        _ => Vec::new(),
    }
}

/// Collect the associated types of the type parameters `params` that `type_` mentions:
/// `T::Item`, `<T as Iterator>::Item`.
fn collect_projections<'a>(
    type_: &'a syn::Type,
    params: &[&syn::Ident],
    out: &mut Vec<&'a syn::Type>,
) {
    match type_ {
        syn::Type::Path(path) => {
            let is_projection = match &path.qself {
                Some(qself) => mentions_param(&qself.ty, params),
                None => {
                    path.path.segments.len() > 1
                        && path
                            .path
                            .segments
                            .first()
                            .is_some_and(|segment| params.contains(&&segment.ident))
                }
            };
            if is_projection {
                if !out.contains(&type_) {
                    out.push(type_);
                }
                return;
            }
            for segment in &path.path.segments {
                if let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments {
                    for argument in &arguments.args {
                        if let syn::GenericArgument::Type(type_) = argument {
                            collect_projections(type_, params, out);
                        }
                    }
                }
            }
        }
        syn::Type::Array(type_) => collect_projections(&type_.elem, params, out),
        syn::Type::Slice(type_) => collect_projections(&type_.elem, params, out),
        syn::Type::Reference(type_) => collect_projections(&type_.elem, params, out),
        syn::Type::Ptr(type_) => collect_projections(&type_.elem, params, out),
        syn::Type::Paren(type_) => collect_projections(&type_.elem, params, out),
        syn::Type::Group(type_) => collect_projections(&type_.elem, params, out),
        syn::Type::Tuple(type_) => {
            for element in &type_.elems {
                collect_projections(element, params, out);
            }
        }
        _ => {}
    }
}

/// Whether `type_` is one of the type parameters `params`.
fn mentions_param(type_: &syn::Type, params: &[&syn::Ident]) -> bool {
    match type_ {
        syn::Type::Path(path) => {
            path.qself.is_none()
                && path
                    .path
                    .get_ident()
                    .is_some_and(|ident| params.contains(&ident))
        }
        syn::Type::Paren(type_) => mentions_param(&type_.elem, params),
        syn::Type::Group(type_) => mentions_param(&type_.elem, params),
        _ => false,
    }
}
