use {
    crate::{
        Context, ScopePath, bail,
        definitions::{Knowns, Parameters},
        error::{ErrorLevel, Result},
        packages::Definitions,
        scoped::{self, ClosureSpans},
        type_::{FnType, Type},
        type_check::{
            LocalId,
            block::Block,
            check::check_function_or_const,
            resolver::{AnalysisInput, FunctionOrConstBody, ScopedBody},
        },
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::{Ident, Span},
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, sync::Arc},
    syn::spanned::Spanned,
};

/// Everything the analysis of one function needs to know about it.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct FunctionAnalysisInput {
    syn_repr: SynFn,
    /// The body, as built by scope initialization. `None` for a declaration without a body.
    #[serde(with = "serde_rc")]
    body: Option<Arc<scoped::Block>>,
    generics: Parameters,
    impl_or_trait_generics: Option<Parameters>,
    /// The bounds as declared, never substituted. The body is analysed generically, so
    /// these must still speak about the function's own parameters -- the `Knowns` on an
    /// instantiated `FunctionDefinition` speak about the call site's types instead.
    knowns: Knowns,
    fn_type: FnType,
    fn_scope_path: ScopePath,
}

impl FunctionAnalysisInput {
    pub fn new(
        syn_repr: SynFn,
        body: Option<Arc<scoped::Block>>,
        generics: Parameters,
        impl_or_trait_generics: Option<Parameters>,
        knowns: Knowns,
        fn_type: FnType,
        fn_scope_path: ScopePath,
    ) -> Self {
        Self {
            syn_repr,
            body,
            generics,
            impl_or_trait_generics,
            knowns,
            fn_type,
            fn_scope_path,
        }
    }

    /// Whether the function has a body to analyze. A trait method declaration doesn't.
    pub fn has_body(&self) -> bool {
        self.body.is_some()
    }

    pub fn ident(&self) -> Result<&Ident> {
        // Ident is only absent for closures, which are not supposed to be analyzed on their own.
        self.syn_repr.ident().context(
            ErrorLevel::Detailed,
            "invalid syn_repr in FunctionAnalysisInput",
        )
    }

    pub fn is_trait_default(&self) -> bool {
        self.syn_repr.is_trait_default()
    }

    pub fn return_type_span(&self) -> Cow<'_, Span> {
        self.syn_repr.return_type_span()
    }

    pub fn arguments_span(&self) -> Cow<'_, Span> {
        self.syn_repr.arguments_span()
    }
}

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynFn {
    Regular(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ItemFn>,
    ),
    Associated(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ImplItemFn>,
    ),
    TraitDefault(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::TraitItemFn>,
    ),
    Closure(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<ClosureSpans>,
    ),
}

impl SynFn {
    pub fn signature(&self) -> Option<&syn::Signature> {
        match self {
            SynFn::Regular(item) => Some(&item.sig),
            SynFn::Associated(item) => Some(&item.sig),
            SynFn::TraitDefault(item) => Some(&item.sig),
            SynFn::Closure(_) => None,
        }
    }

    pub fn return_type_span(&self) -> Cow<'_, Span> {
        let sig = match self {
            SynFn::Regular(item) => &item.sig,
            SynFn::Associated(item) => &item.sig,
            SynFn::TraitDefault(item) => &item.sig,
            SynFn::Closure(item) => return Cow::Borrowed(&item.return_type),
        };
        match &sig.output {
            syn::ReturnType::Default => Cow::Borrowed(sig.ident.span()),
            syn::ReturnType::Type(_, type_) => type_.span(),
        }
    }

    /// Whether the function says what it returns. One that does not returns `()`.
    pub fn has_return_type(&self) -> bool {
        match self.signature() {
            Some(signature) => matches!(signature.output, syn::ReturnType::Type(..)),
            None => true,
        }
    }

    pub fn arguments_span(&self) -> Cow<'_, Span> {
        let sig = match self {
            SynFn::Regular(item) => &item.sig,
            SynFn::Associated(item) => &item.sig,
            SynFn::TraitDefault(item) => &item.sig,
            SynFn::Closure(item) => return Cow::Borrowed(&item.arguments),
        };
        sig.inputs.span()
    }

    pub fn ident(&self) -> Option<&Ident> {
        self.signature().map(|sig| &sig.ident)
    }

    pub fn primary_span(&self) -> Cow<'_, Span> {
        let sig = match self {
            SynFn::Regular(item) => &item.sig,
            SynFn::Associated(item) => &item.sig,
            SynFn::TraitDefault(item) => &item.sig,
            SynFn::Closure(item) => {
                return item.or1_token.span();
            }
        };
        Cow::Borrowed(sig.ident.span())
    }

    /// Returns `true` if the syn fn is [`TraitDefault`].
    ///
    /// [`TraitDefault`]: SynFn::TraitDefault
    #[must_use]
    pub fn is_trait_default(&self) -> bool {
        matches!(self, Self::TraitDefault(..))
    }

    /// Returns `true` if the syn fn is [`Associated`].
    ///
    /// [`Associated`]: SynFn::Associated
    #[must_use]
    #[allow(dead_code)]
    pub fn is_associated(&self) -> bool {
        matches!(self, Self::Associated(..))
    }

    /// Returns `true` if the syn fn is [`Regular`].
    ///
    /// [`Regular`]: SynFn::Regular
    #[must_use]
    #[allow(dead_code)]
    pub fn is_regular(&self) -> bool {
        matches!(self, Self::Regular(..))
    }
}

/// A function body with every path resolved and every expression typed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionBody {
    /// The function this is the body of.
    scope_path: ScopePath,
    locals: IndexMap<LocalId, Type>,
    block: Block,
    return_type: Type,
    knowns: Knowns,
    syn_repr: SynFn,
    /// The signature of the function as it is declared, with its lifetimes. `None` for a
    /// body that is not a declared function's: a closure, or a generated one.
    signature: Option<FnType>,
}

impl FunctionBody {
    pub(super) fn new(
        scope_path: ScopePath,
        locals: IndexMap<LocalId, Type>,
        return_type: Type,
        block: Block,
        knowns: Knowns,
        syn_repr: SynFn,
        signature: Option<FnType>,
    ) -> Self {
        Self {
            scope_path,
            locals,
            return_type,
            block,
            knowns,
            syn_repr,
            signature,
        }
    }

    pub(super) fn signature(&self) -> Option<&FnType> {
        self.signature.as_ref()
    }

    pub(super) fn scope_path(&self) -> &ScopePath {
        &self.scope_path
    }

    pub fn parse(context: Definitions<'_>, input: &FunctionAnalysisInput) -> Result<Self> {
        let output = check_function_or_const(
            context,
            &AnalysisInput {
                syn_repr: input.syn_repr.clone().into(),
                body: ScopedBody::Fn(
                    input
                        .body
                        .clone()
                        .context(ErrorLevel::Detailed, "function has no body to analyze")?,
                ),
                params: input.generics.clone(),
                impl_or_trait_params: input.impl_or_trait_generics.clone(),
                type_: input.fn_type.clone().into(),
                scope_path: input.fn_scope_path.clone(),
                knowns: input.knowns.clone(),
            },
        )?;
        let FunctionOrConstBody::Function(output) = output else {
            bail!(ErrorLevel::Detailed, "expected function");
        };
        Ok(output)
    }

    pub(super) fn locals(&self) -> &IndexMap<LocalId, Type> {
        &self.locals
    }

    pub(super) fn block(&self) -> &Block {
        &self.block
    }

    pub(super) fn syn_repr(&self) -> &SynFn {
        &self.syn_repr
    }

    pub fn return_type(&self) -> &Type {
        &self.return_type
    }

    pub fn knowns(&self) -> &Knowns {
        &self.knowns
    }
}
