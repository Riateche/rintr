use {
    crate::{
        Error, ErrorId,
        error::{ErrorLevel, Result},
    },
    proc_macro2::TokenStream,
};

/// Parse source content as `TokenStream` or return an improved error.
pub fn parse_tokens(name: &str, content: &str) -> Result<TokenStream> {
    match TokenStream::parse_with_name(name, content) {
        Ok(tokens) => Ok(tokens),
        Err(err) => {
            let span = err.span();
            Err(Error::new(
                ErrorId::Tokenizer,
                span,
                "syntax error",
                "syntax error",
                ErrorLevel::Detailed,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use {
        super::parse_tokens,
        crate::error::{Context, ErrorLevel, Result},
        syn::spanned::Spanned,
    };

    #[test]
    fn proc_macro_returns_file_names() -> Result<()> {
        crate::tracing::init_for_test();
        let content = "enum A { B, C }";
        let tokens = parse_tokens("/a/b/enums.rs", content)?;
        let ast: syn::File = syn::parse2(tokens).context(ErrorLevel::Detailed, "parse error")?;
        let span = ast.span();
        assert_eq!(&**span.file_content(), content);
        assert_eq!(&**span.file(), "/a/b/enums.rs");

        let content2 = "struct S {}";
        let tokens2 = parse_tokens("/a/b/structs.rs", content2)?;
        let ast2: syn::File = syn::parse2(tokens2).context(ErrorLevel::Detailed, "parse error")?;
        let span2 = ast2.span();
        assert_eq!(&**span2.file_content(), content2);
        assert_eq!(&**span2.file(), "/a/b/structs.rs");
        // Check that old span still points to the correct source.
        assert_eq!(&**span.file_content(), content);
        assert_eq!(&**span.file(), "/a/b/enums.rs");

        let content3 = "trait T {}";
        let tokens3 = parse_tokens("<unnamed>", content3)?;
        let ast3: syn::File = syn::parse2(tokens3).context(ErrorLevel::Detailed, "parse error")?;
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
