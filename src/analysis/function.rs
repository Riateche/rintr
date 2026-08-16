use {
    crate::{
        ScopePath,
        analysis::{
            Block, LocalBindingIdent,
            resolver::{AnalysisInput, FunctionOrConstBody, resolve_function_or_const},
        },
        bail,
        context::InterpreterContext,
        definitions::TypeParameters,
        error::{ErrorLevel, Result},
        type_::{FnType, Type},
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::{Ident, Span},
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, sync::Arc},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionAnalysisInput {
    #[serde(with = "serde_rc")]
    pub syn_repr: Arc<SynFn>,
    pub generics: TypeParameters,
    pub impl_or_trait_generics: Option<TypeParameters>,
    pub fn_type: FnType,
    pub fn_scope_path: ScopePath,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionBody {
    pub locals: IndexMap<LocalBindingIdent, Type>,
    pub block: Block,
    #[serde(with = "serde_rc")]
    pub syn_repr: Arc<SynFn>,
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynFn {
    Regular(syn::ItemFn),
    Associated(syn::ImplItemFn),
    TraitDefault(syn::TraitItemFn),
}

impl SynFn {
    pub fn signature(&self) -> &syn::Signature {
        match self {
            SynFn::Regular(item) => &item.sig,
            SynFn::Associated(item) => &item.sig,
            SynFn::TraitDefault(item) => &item.sig,
        }
    }

    pub fn return_type_span(&self) -> Cow<'_, Span> {
        let sig = self.signature();
        match &sig.output {
            syn::ReturnType::Default => Cow::Borrowed(sig.ident.span()),
            syn::ReturnType::Type(_, type_) => type_.span(),
        }
    }

    pub fn block(&self) -> Option<&syn::Block> {
        match self {
            SynFn::Regular(item) => Some(&item.block),
            SynFn::Associated(item) => Some(&item.block),
            SynFn::TraitDefault(item) => item.default.as_ref(),
        }
    }

    pub fn ident(&self) -> &Ident {
        &self.signature().ident
    }
}

impl FunctionBody {
    pub fn parse(context: &InterpreterContext, input: &FunctionAnalysisInput) -> Result<Self> {
        let output = resolve_function_or_const(
            context,
            &AnalysisInput {
                syn_repr: input.syn_repr.clone().into(),
                generics: input.generics.clone(),
                impl_or_trait_generics: input.impl_or_trait_generics.clone(),
                type_: input.fn_type.clone().into(),
                scope_path: input.fn_scope_path.clone(),
            },
        )?;
        let FunctionOrConstBody::Function(output) = output else {
            bail!(ErrorLevel::Detailed, "expected function");
        };
        Ok(output)
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let mut new_locals = IndexMap::new();
        for (ident, type_) in &self.locals {
            new_locals.insert(
                ident.clone(),
                type_.substitute_params(context, span, mapping, error_level)?,
            );
        }
        Ok(Self {
            locals: new_locals,
            block: self
                .block
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
