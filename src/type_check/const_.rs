use {
    super::resolver::AnalysisInput,
    crate::{
        ErrorLevel, Result, ScopePath, bail,
        definitions::{Knowns, Parameters},
        packages::Definitions,
        type_::Type,
        type_check::{
            LocalId,
            expression::Expression,
            resolver::{FunctionOrConstBody, resolve_function_or_const},
        },
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, sync::Arc},
    syn::{Ident, spanned::Spanned},
};

/// A const body with every path resolved and every expression typed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstBody {
    locals: IndexMap<LocalId, Type>,
    expression: Expression,
    knowns: Knowns,
    syn_repr: SynConst,
}

impl ConstBody {
    pub fn new(
        locals: IndexMap<LocalId, Type>,
        expression: Expression,
        knowns: Knowns,
        syn_repr: SynConst,
    ) -> Self {
        Self {
            locals,
            expression,
            knowns,
            syn_repr,
        }
    }

    pub fn parse(context: Definitions<'_>, input: &ConstAnalysisInput) -> Result<ConstBody> {
        let output = resolve_function_or_const(
            context,
            &AnalysisInput {
                syn_repr: input.syn_repr.clone().into(),
                params: Parameters::empty(),
                impl_or_trait_params: input.impl_or_trait_params.clone(),
                type_: input.type_.clone(),
                scope_path: input.parent_scope_path.clone(),
                knowns: input.knowns.clone(),
            },
        )?;
        let FunctionOrConstBody::Const(output) = output else {
            bail!(ErrorLevel::Detailed, "expected const");
        };
        Ok(output)
    }

    pub(super) fn locals(&self) -> &IndexMap<LocalId, Type> {
        &self.locals
    }

    pub(super) fn expression(&self) -> &Expression {
        &self.expression
    }

    pub(super) fn syn_repr(&self) -> &SynConst {
        &self.syn_repr
    }

    pub fn knowns(&self) -> &Knowns {
        &self.knowns
    }
}

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynConst {
    Regular(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ItemConst>,
    ),
    Impl(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ImplItemConst>,
    ),
    Trait(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::TraitItemConst>,
    ),
    /// Discriminant of an enum variant (`Variant = expr`). It is not a `const` item, but
    /// it is analyzed and evaluated exactly like one.
    Discriminant(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::Variant>,
    ),
}

impl SynConst {
    pub fn ident(&self) -> &Ident {
        match self {
            SynConst::Regular(item) => &item.ident,
            SynConst::Impl(item) => &item.ident,
            SynConst::Trait(item) => &item.ident,
            SynConst::Discriminant(item) => &item.ident,
        }
    }

    pub fn expr(&self) -> Option<&syn::Expr> {
        match self {
            SynConst::Regular(item) => Some(&item.expr),
            SynConst::Impl(item) => Some(&item.expr),
            SynConst::Trait(item) => item.default.as_ref().map(|(_eq, expr)| expr),
            SynConst::Discriminant(item) => item.discriminant.as_ref().map(|(_eq, expr)| expr),
        }
    }

    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynConst::Regular(item) => item.span(),
            SynConst::Impl(item) => item.span(),
            SynConst::Trait(item) => item.span(),
            SynConst::Discriminant(item) => item.span(),
        }
    }

    /// Returns `true` if the syn const is [`Trait`].
    ///
    /// [`Trait`]: SynConst::Trait
    #[must_use]
    pub fn is_trait(&self) -> bool {
        matches!(self, Self::Trait(..))
    }
}

/// Everything the analysis of one const needs to know about it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstAnalysisInput {
    syn_repr: SynConst,
    /// The enclosing `impl`'s or trait's parameters as declared, never substituted: the
    /// body is analysed once, generically, and each use site substitutes into the result.
    impl_or_trait_params: Option<Parameters>,
    /// The bounds as declared, for the same reason.
    knowns: Knowns,
    type_: Type,
    parent_scope_path: ScopePath,
}

impl ConstAnalysisInput {
    pub fn new(
        syn_repr: SynConst,
        impl_or_trait_params: Option<Parameters>,
        knowns: Knowns,
        type_: Type,
        parent_scope_path: ScopePath,
    ) -> Self {
        Self {
            syn_repr,
            impl_or_trait_params,
            knowns,
            type_,
            parent_scope_path,
        }
    }

    pub fn is_in_trait(&self) -> bool {
        self.syn_repr.is_trait()
    }
}
