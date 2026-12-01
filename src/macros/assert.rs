//! `assert!` and `assert_eq!`, expanded the way `rustc` expands them.
//!
//! `assert!` is built into the compiler and `assert_eq!` is declared in `core` with
//! `macro_rules!`. Either way an invocation is gone before anything is type checked, and a
//! failure is a panic raised by `core::panicking` like any other.

use {
    crate::{
        Error, ErrorId, Result,
        error::{ErrorLevel, syntax_error},
    },
    proc_macro2::{Span, TokenStream},
    quote::{ToTokens, quote_spanned},
    syn::{Token, parse::Parser, spanned::Spanned},
};

/// The arguments of an assertion: the `count` expressions that are asserted about, and what
/// is left for the message once the comma after them is taken.
fn parse_arguments(
    macro_: &syn::Macro,
    count: usize,
) -> Result<(Vec<syn::Expr>, Option<TokenStream>)> {
    let parser = |input: syn::parse::ParseStream<'_>| {
        let mut expressions = Vec::with_capacity(count);
        for index in 0..count {
            if index > 0 {
                input.parse::<Token![,]>()?;
            }
            expressions.push(input.parse::<syn::Expr>()?);
        }
        let mut message = None;
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
            let rest: TokenStream = input.parse()?;
            // A trailing comma leaves nothing to say.
            if !rest.is_empty() {
                message = Some(rest);
            }
        }
        Ok((expressions, message))
    };
    parser.parse2(macro_.tokens.clone()).map_err(|error| {
        // An error about what is missing at the end of the arguments has no location of
        // its own.
        if error.span().source_text().is_empty() {
            Error::new(
                ErrorId::SyntaxError,
                macro_,
                &error,
                "invalid syntax",
                ErrorLevel::Detailed,
            )
        } else {
            syntax_error(&error, ErrorLevel::Detailed)
        }
    })
}

/// `assert!(condition)` and `assert!(condition, "format", arguments..)`:
///
/// ```ignore
/// if !condition { ::core::panicking::panic("assertion failed: condition") }
/// if !condition { ::core::panicking::panic_fmt(format_args!("format", arguments..)) }
/// ```
pub fn expand_assert(macro_: &syn::Macro, span: Span) -> Result<TokenStream> {
    let (expressions, message) = parse_arguments(macro_, 1)?;
    let condition = &expressions[0];
    let panic = match message {
        Some(message) => quote_spanned! { span =>
            ::core::panicking::panic_fmt(::core::format_args!(#message))
        },
        None => {
            let text = format!("assertion failed: {}", source_text(condition));
            quote_spanned! { span => ::core::panicking::panic(#text) }
        }
    };
    // The parentheses stand for the grouping the compiler gets from negating the
    // condition as a whole, whatever operators it is written with. The negation is
    // located at the condition, so that is where a condition of another type is reported.
    let condition_span = condition.span().into_owned();
    let negated = quote_spanned! { condition_span => !(#condition) };
    Ok(quote_spanned! { span =>
        if #negated {
            #panic
        }
    })
}

/// `assert_eq!(left, right)` and `assert_eq!(left, right, "format", arguments..)`:
///
/// ```ignore
/// match (&left, &right) {
///     (left_val, right_val) => {
///         if !(*left_val == *right_val) {
///             let kind = ::core::panicking::AssertKind::Eq;
///             ::core::panicking::assert_failed(
///                 kind, &*left_val, &*right_val, ::core::option::Option::None,
///             );
///         }
///     }
/// }
/// ```
///
/// With a message, the last argument is `Option::Some(format_args!("format", arguments..))`.
pub fn expand_assert_eq(macro_: &syn::Macro, span: Span) -> Result<TokenStream> {
    let (expressions, message) = parse_arguments(macro_, 2)?;
    let (left, right) = (&expressions[0], &expressions[1]);
    let message = match message {
        Some(message) => quote_spanned! { span =>
            ::core::option::Option::Some(::core::format_args!(#message))
        },
        None => quote_spanned! { span => ::core::option::Option::None },
    };
    // Each operand is parenthesized, to be borrowed as a whole: in a `macro_rules!`
    // expansion an expression argument stays one expression whatever surrounds it.
    Ok(quote_spanned! { span =>
        match (&(#left), &(#right)) {
            (left_val, right_val) => {
                if !(*left_val == *right_val) {
                    let kind = ::core::panicking::AssertKind::Eq;
                    ::core::panicking::assert_failed(kind, &*left_val, &*right_val, #message);
                }
            }
        }
    })
}

/// The condition as it is shown in the message of a failed `assert!`: as it was written,
/// when the source is at hand, and as its tokens print otherwise.
fn source_text(expression: &syn::Expr) -> String {
    let text = expression.span().source_text().to_string();
    if text.is_empty() {
        expression.to_token_stream().to_string()
    } else {
        text
    }
}
