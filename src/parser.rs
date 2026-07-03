use {
    proc_macro2::TokenStream,
    quote::ToTokens,
    serde::{Deserialize, Serialize},
    syn::{
        Attribute, Ident, Token, braced,
        parse::{Parse, ParseStream},
        token,
    },
};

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
