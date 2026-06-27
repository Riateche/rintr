//! Passing file path information using `proc_macro2::Span`.
//!
//! `proc_macro2` doesn't let us supply the path to the file that's being parsed.
//! However, every time we call `TokenStream::from_str`, the fallback implementation
//! in `proc_macro2::fallback::TokenStream::from_str_checked` creates a new file entry
//! in its `SOURCE_MAP` thread local variable. The `span.file()` method in the fallback
//! implementation always returns "<parsed string {i}>", where `i` is the index
//! of the corresponding file entry in `SOURCE_MAP`. This means that it returns a unique
//! string per `TokenStream::from_str` call. In this module, we use our own
//! thread local variable to keep a mapping between the `proc_macro2`'s fake file name
//! ("<parsed string {i}>") and the actual `Source` value. Then we provide
//! `SpanExt::source` to fetch this value using the span.
//!
//! If a token stream is created without using `parse_tokens`, our `MAPPING` will not
//! have the corresponding value, so `SpanExt::source` will return `None`. This is
//! considered valid (albeit undesired).
//!
//! ## Thread safety
//!
//! `proc_macro2` exposes non-`Send` types and uses thread locals internally to keep the source map.
//! `Span`s cannot leave the thread in which they were created, so they will always use the correct
//! `MAPPING` value.
//!
//! Even if our `span` module is called from different threads simultaneously, these calls cannot
//! influence each other. Our thread local will always stay in sync with `proc_macro2`'s thread local
//! in every thread.

use {
    crate::{
        error::{Error, ErrorId},
        source::{Source, WeakSource},
    },
    proc_macro2::{Span, TokenStream},
    std::{cell::RefCell, collections::HashMap, str::FromStr},
    syn::spanned::Spanned,
};

thread_local! {
    /// Mapping from proc-macro2 fake file name to real source info.
    static MAPPING: RefCell<HashMap<String, WeakSource>> = RefCell::new(HashMap::new());
}

fn register_span(span: &Span, source: &Source) {
    let fake_name = span.file();
    MAPPING.with(|mapping| {
        let mut mapping = mapping.borrow_mut();
        let _old = mapping.insert(fake_name.clone(), source.downgrade());
        //debug_assert!(old.is_none(), "duplicate fake file name: {fake_name:?}");
    });
}

/// Parse source content as `TokenStream` and attach source information to all created spans.
pub fn parse_tokens(source: &Source) -> anyhow::Result<TokenStream> {
    match TokenStream::from_str(source.content()) {
        Ok(tokens) => {
            register_span(&tokens.span(), source);
            Ok(tokens)
        }
        Err(err) => {
            register_span(&err.span(), source);
            let span = err.span();
            Err(Error::single(
                ErrorId::Tokenizer,
                &span,
                "syntax error".into(),
                "syntax error".into(),
            )
            .into())
        }
    }
}

pub trait SpanExt {
    /// Returns the source information attached to this span, or `None` if it wasn't
    /// created with `parse_tokens`.
    fn source(&self) -> Option<Source>;
}

impl SpanExt for Span {
    fn source(&self) -> Option<Source> {
        MAPPING.with(|mapping| {
            let mapping = mapping.borrow();
            mapping.get(&self.file()).and_then(|s| s.upgrade())
        })
    }
}

#[cfg(test)]
mod tests {
    use {
        crate::{
            source::SourceKind,
            span::{Source, SpanExt, parse_tokens},
        },
        syn::spanned::Spanned,
    };

    #[test]
    fn proc_macro_returns_file_names() -> anyhow::Result<()> {
        crate::tracing::init_for_test();
        let content = "enum A { B, C }";
        let source = Source::new(SourceKind::File("/a/b/enums.rs".into()), content.into());
        let tokens = parse_tokens(&source)?;
        let ast: syn::File =
            syn::parse2(tokens).map_err(|e| anyhow::anyhow!("parse error: {e}"))?;
        let span = ast.span();
        assert_eq!(span.source().as_ref().map(|s| s.id()), Some(source.id()));

        let content2 = "struct S {}";
        let source2 = Source::new(SourceKind::File("/a/b/structs.rs".into()), content2.into());
        let tokens2 = parse_tokens(&source2)?;
        let ast2: syn::File =
            syn::parse2(tokens2).map_err(|e| anyhow::anyhow!("parse error: {e}"))?;
        let span2 = ast2.span();
        assert_eq!(span2.source().as_ref().map(|s| s.id()), Some(source2.id()));
        // Check that old span still points to the correct source.
        assert_eq!(span.source().as_ref().map(|s| s.id()), Some(source.id()));

        let content3 = "trait T {}";
        let source3 = Source::new(SourceKind::UnnamedFragment, content3.into());
        let tokens3 = parse_tokens(&source3)?;
        let ast3: syn::File =
            syn::parse2(tokens3).map_err(|e| anyhow::anyhow!("parse error: {e}"))?;
        let span3 = ast3.span();
        assert_eq!(span3.source().as_ref().map(|s| s.id()), Some(source3.id()));
        // Check that old spans still point to the correct source.
        assert_eq!(span.source().as_ref().map(|s| s.id()), Some(source.id()));
        assert_eq!(span2.source().as_ref().map(|s| s.id()), Some(source2.id()));

        drop(source);
        drop(source2);
        drop(source3);
        assert_eq!(span2.source().map(|s| s.id()), None);

        Ok(())
    }
}
