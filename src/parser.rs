use {
    crate::{
        Error, ErrorId,
        error::{ErrorLevel, Result},
    },
    proc_macro2::TokenStream,
    quote::ToTokens,
    serde::{Deserialize, Serialize},
    syn::{
        Attribute, Ident, Token, braced,
        parse::{Parse, ParseStream},
        token,
    },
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

#[derive(Debug)]
pub struct NightlyMacroItem {
    #[expect(dead_code)]
    pub attrs: Vec<Attribute>,
    pub vis: syn::Visibility,
    #[expect(dead_code)]
    pub macro_token: token::Macro,
    pub ident: Ident,
    #[expect(dead_code)]
    pub body: TokenStream,
}

impl Parse for NightlyMacroItem {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let attrs = input.call(Attribute::parse_outer)?;
        let vis: syn::Visibility = input.parse()?;
        let macro_token: token::Macro = input.parse()?;
        let name: Ident = input.parse()?;

        let content;
        braced!(content in input);
        let body: TokenStream = content.parse()?;

        Ok(Self {
            attrs,
            vis,
            macro_token,
            ident: name,
            body,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemFnNoBody {
    pub attrs: Vec<Attribute>,
    pub vis: syn::Visibility,
    pub sig: syn::Signature,
    pub semi: Token![;],
}

impl ToTokens for ItemFnNoBody {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        for attr in &self.attrs {
            attr.to_tokens(tokens);
        }
        self.vis.to_tokens(tokens);
        self.sig.to_tokens(tokens);
        self.semi.to_tokens(tokens);
    }
}

impl Parse for ItemFnNoBody {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let attrs = input.call(Attribute::parse_outer)?;
        let vis: syn::Visibility = input.parse()?;
        let sig: syn::Signature = input.parse()?;
        let semi: Token![;] = input.parse()?;
        Ok(Self {
            attrs,
            vis,
            sig,
            semi,
        })
    }
}

#[cfg(test)]
mod tests {
    use {
        super::parse_tokens,
        crate::error::{Context1, ErrorLevel, Result},
        syn::spanned::Spanned,
    };

    #[test]
    fn proc_macro_returns_file_names() -> Result<()> {
        crate::tracing::init_for_test();
        let content = "enum A { B, C }";
        let tokens = parse_tokens("/a/b/enums.rs", content)?;
        let ast: syn::File = syn::parse2(tokens).context1(ErrorLevel::Detailed, "parse error")?;
        let span = ast.span();
        assert_eq!(&**span.file_content(), content);
        assert_eq!(&**span.file(), "/a/b/enums.rs");

        let content2 = "struct S {}";
        let tokens2 = parse_tokens("/a/b/structs.rs", content2)?;
        let ast2: syn::File = syn::parse2(tokens2).context1(ErrorLevel::Detailed, "parse error")?;
        let span2 = ast2.span();
        assert_eq!(&**span2.file_content(), content2);
        assert_eq!(&**span2.file(), "/a/b/structs.rs");
        // Check that old span still points to the correct source.
        assert_eq!(&**span.file_content(), content);
        assert_eq!(&**span.file(), "/a/b/enums.rs");

        let content3 = "trait T {}";
        let tokens3 = parse_tokens("<unnamed>", content3)?;
        let ast3: syn::File = syn::parse2(tokens3).context1(ErrorLevel::Detailed, "parse error")?;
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
