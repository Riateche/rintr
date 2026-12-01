mod assert;
mod derive;
mod format_args;
mod walk;

use {
    crate::{Result, macros::walk::expand_macros_in_item},
    proc_macro2::{Span, TokenStream},
    quote::{ToTokens, quote_spanned},
};

/// The name our expansions use for the `alloc` crate, in place of the `$crate` the real
/// `format!` is declared with.
///
/// `alloc` is only in the extern prelude of a crate that says `extern crate alloc;`, and
/// `println!` has to work in the ones that do not. Path resolution takes this segment
/// straight to the `alloc` dependency.
pub const MACRO_ALLOC_CRATE: &str = "__rintr_alloc";

pub fn expand_macros(ast: &mut syn::File) -> Result<()> {
    for item in &mut ast.items {
        expand_macros_in_item(item)?;
    }
    derive::expand_derives_in_items(&mut ast.items)?;

    Ok(())
}

/// Expand one macro invocation, or leave it to analysis if we do not implement it.
///
/// Expansion happens straight after parsing, so nothing here may depend on a type: this is
/// the same point in the pipeline at which `rustc` lowers `format_args!`, and for the same
/// reason -- the format string decides the shape of the expansion all by itself.
fn expand_macro(macro_: &syn::Macro) -> Result<Option<TokenStream>> {
    // The path's last segment, rather than the whole invocation: the generated tokens all
    // take this span, and `Spanned::span` on the invocation would walk its token stream.
    let Some(name) = macro_.path.segments.last() else {
        return Ok(None);
    };
    let span: Span = name.ident.span().clone();
    // `alloc::__export::format_args` is the path `format!` expands to, and
    // `core::format_args` the one the assertions do.
    if (macro_.path.leading_colon.is_none() && name.ident == "format_args")
        || is_absolute_path(&macro_.path, &["alloc", "__export", "format_args"])
        || is_absolute_path(
            &macro_.path,
            &[MACRO_ALLOC_CRATE, "__export", "format_args"],
        )
        || is_absolute_path(&macro_.path, &["core", "format_args"])
    {
        return Ok(Some(format_args::expand(macro_, span)?));
    }
    if macro_.path.is_ident("format") {
        return Ok(Some(expand_format(&macro_.tokens, span)));
    }
    if macro_.path.is_ident("println") {
        return Ok(Some(expand_println(macro_, span)));
    }
    if macro_.path.is_ident("assert") {
        return Ok(Some(assert::expand_assert(macro_, span)?));
    }
    if macro_.path.is_ident("assert_eq") {
        return Ok(Some(assert::expand_assert_eq(macro_, span)?));
    }

    Ok(None)
}

/// `alloc::format!`, as declared, with `$crate` as [`MACRO_ALLOC_CRATE`]: the bundled `alloc` comes with
/// its own invocations already expanded, so an invocation reaching us is never from inside it.
fn expand_format(arguments: &TokenStream, span: Span) -> TokenStream {
    quote_spanned! { span =>
        ::__rintr_alloc::__export::must_use({
            ::__rintr_alloc::fmt::format(::__rintr_alloc::__export::format_args!(#arguments))
        })
    }
}

/// `println!` expands to `core::__rintr::println(&alloc::fmt::format(format_args!(..)))`
/// until `std` support is added.
fn expand_println(macro_: &syn::Macro, span: Span) -> TokenStream {
    let arguments = if macro_.tokens.is_empty() {
        // `println!()` - just a newline.
        syn::LitStr::new("", span.clone()).to_token_stream()
    } else {
        macro_.tokens.clone()
    };
    // Not `format!`, whose block would end the temporaries of the arguments before the
    // line is printed: they live until the end of the statement, as with `std`'s `println!`.
    quote_spanned! { span =>
        ::core::__rintr::println(
            &::__rintr_alloc::fmt::format(::__rintr_alloc::__export::format_args!(#arguments))
        )
    }
}

/// Whether `path` is `::segments[0]::segments[1]::..`, with no generic arguments.
fn is_absolute_path(path: &syn::Path, segments: &[&str]) -> bool {
    path.leading_colon.is_some()
        && path.segments.len() == segments.len()
        && path
            .segments
            .iter()
            .zip(segments)
            .all(|(segment, name)| segment.ident == name && segment.arguments.is_none())
}
