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
    crate::error::{Error, ErrorId},
    proc_macro2::TokenStream,
};

/// Parse source content as `TokenStream` and attach source information to all created spans.
pub fn parse_tokens(name: &str, content: &str) -> anyhow::Result<TokenStream> {
    match TokenStream::parse_with_name(name, content) {
        Ok(tokens) => Ok(tokens),
        Err(err) => {
            let span = err.span();
            Err(Error::single(
                ErrorId::Tokenizer,
                span,
                "syntax error".into(),
                "syntax error".into(),
            )
            .into())
        }
    }
}

#[cfg(test)]
mod tests {
    use {crate::span::parse_tokens, syn::spanned::Spanned};

    #[test]
    fn proc_macro_returns_file_names() -> anyhow::Result<()> {
        crate::tracing::init_for_test();
        let content = "enum A { B, C }";
        let tokens = parse_tokens("/a/b/enums.rs", content)?;
        let ast: syn::File =
            syn::parse2(tokens).map_err(|e| anyhow::anyhow!("parse error: {e}"))?;
        let span = ast.span();
        assert_eq!(&**span.file_content(), content);
        assert_eq!(&**span.file(), "/a/b/enums.rs");

        let content2 = "struct S {}";
        let tokens2 = parse_tokens("/a/b/structs.rs", content2)?;
        let ast2: syn::File =
            syn::parse2(tokens2).map_err(|e| anyhow::anyhow!("parse error: {e}"))?;
        let span2 = ast2.span();
        assert_eq!(&**span2.file_content(), content2);
        assert_eq!(&**span2.file(), "/a/b/structs.rs");
        // Check that old span still points to the correct source.
        assert_eq!(&**span.file_content(), content);
        assert_eq!(&**span.file(), "/a/b/enums.rs");

        let content3 = "trait T {}";
        let tokens3 = parse_tokens("<unnamed>", content3)?;
        let ast3: syn::File =
            syn::parse2(tokens3).map_err(|e| anyhow::anyhow!("parse error: {e}"))?;
        let span3 = ast3.span();
        assert_eq!(&**span3.file_content(), content3);
        assert_eq!(&**span3.file(), "<unnamed>");
        // Check that old spans still point to the correct source.
        assert_eq!(&**span2.file_content(), content2);
        assert_eq!(&**span2.file(), "/a/b/structs.rs");
        assert_eq!(&**span.file_content(), content);
        assert_eq!(&**span.file(), "/a/b/enums.rs");
        Ok(())
    }
}
