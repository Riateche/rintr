use {
    crate::{
        Error, ScopePath,
        analysis::{
            LocalBindingIdent, StackFrameSizeInfo,
            block::Block,
            populate_stack_space,
            resolver::{AnalysisInput, FunctionOrConstBody, resolve_function_or_const},
        },
        bail,
        definitions::TypeParameters,
        error::{ErrorLevel, Result},
        execution::{ExecutionContext, ExpressionOutput, MemoryRef},
        scopes::Definitions,
        type_::{FnType, Type},
    },
    derivative::Derivative,
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::{Ident, Span},
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, sync::Arc},
    syn::spanned::Spanned,
};

/// Everything the analysis of one function needs to know about it.
#[derive(Derivative, Clone, Serialize, Deserialize)]
#[derivative(Debug)]
pub struct FunctionAnalysisInput {
    #[serde(with = "serde_rc")]
    #[derivative(Debug = "ignore")]
    syn_repr: Arc<SynFn>,
    generics: TypeParameters,
    impl_or_trait_generics: Option<TypeParameters>,
    fn_type: FnType,
    fn_scope_path: ScopePath,
}

impl FunctionAnalysisInput {
    pub fn new(
        syn_repr: Arc<SynFn>,
        generics: TypeParameters,
        impl_or_trait_generics: Option<TypeParameters>,
        fn_type: FnType,
        fn_scope_path: ScopePath,
    ) -> Self {
        Self {
            syn_repr,
            generics,
            impl_or_trait_generics,
            fn_type,
            fn_scope_path,
        }
    }

    /// Whether the function has a body to analyze. A trait method declaration doesn't.
    pub fn has_body(&self) -> bool {
        self.syn_repr.block().is_some()
    }

    pub fn ident(&self) -> &Ident {
        self.syn_repr.ident()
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

    pub fn arguments_span(&self) -> Cow<'_, Span> {
        self.signature().inputs.span()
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

    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynFn::Regular(item) => item.span(),
            SynFn::Associated(item) => item.span(),
            SynFn::TraitDefault(item) => item.span(),
        }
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
    locals: IndexMap<LocalBindingIdent, Type>,
    return_local: LocalBindingIdent,
    block: Block,
    #[serde(with = "serde_rc")]
    syn_repr: Arc<SynFn>,
    stack_frame_size_info: Result<StackFrameSizeInfo>,
}

impl FunctionBody {
    pub(super) fn new(
        locals: IndexMap<LocalBindingIdent, Type>,
        return_local: LocalBindingIdent,
        block: Block,
        syn_repr: Arc<SynFn>,
        stack_frame_size_info: Result<StackFrameSizeInfo>,
    ) -> Self {
        Self {
            locals,
            return_local,
            block,
            syn_repr,
            stack_frame_size_info,
        }
    }

    // Superseded by `executable::Body::execute`; removed with the rest of the old path.
    #[allow(dead_code)]
    pub fn execute(
        &self,
        context: &mut ExecutionContext<'_, '_>,
        output_memory: &MemoryRef,
    ) -> Result<ExpressionOutput> {
        self.block.execute(context, output_memory)
    }

    pub fn parse(context: Definitions<'_>, input: &FunctionAnalysisInput) -> Result<Self> {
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

    // Superseded by the executable representation; removed with the rest of the old path.
    #[allow(dead_code)]
    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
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
        let mut new_block = self
            .block
            .substitute_params(context, span, mapping, error_level)?;
        let stack_frame_size_info =
            populate_stack_space(context, &new_locals, &mut new_block, error_level);
        Ok(Self {
            locals: new_locals,
            return_local: self.return_local.clone(),
            block: new_block,
            syn_repr: self.syn_repr.clone(),
            stack_frame_size_info,
        })
    }

    pub(super) fn locals(&self) -> &IndexMap<LocalBindingIdent, Type> {
        &self.locals
    }

    pub(super) fn return_local(&self) -> &LocalBindingIdent {
        &self.return_local
    }

    pub(super) fn block(&self) -> &Block {
        &self.block
    }

    pub(super) fn syn_repr(&self) -> &SynFn {
        &self.syn_repr
    }

    #[allow(dead_code)]
    pub fn stack_frame_size_info(&self) -> Result<&StackFrameSizeInfo, Error> {
        self.stack_frame_size_info.as_ref().map_err(Clone::clone)
    }
}
