use {
    super::resolver::AnalysisInput,
    crate::{
        ErrorLevel, Result, ScopePath,
        analysis::{
            LocalBindingIdent,
            expression::Expression,
            resolver::{FunctionOrConstBody, resolve_function_or_const},
        },
        bail,
        context::InterpreterContext,
        definitions::TypeParameters,
        type_::Type,
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::Ident,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstBody {
    pub locals: IndexMap<LocalBindingIdent, Type>,
    pub expression: Expression,
    #[serde(with = "serde_rc")]
    pub syn_repr: Arc<SynConst>,
}

impl ConstBody {
    pub fn parse(context: &InterpreterContext, input: &ConstAnalysisInput) -> Result<ConstBody> {
        let output = resolve_function_or_const(
            context,
            &AnalysisInput {
                syn_repr: input.syn_repr.clone().into(),
                generics: TypeParameters::empty(),
                impl_or_trait_generics: input.impl_or_trait_generics.clone(),
                type_: input.type_.clone(),
                scope_path: input.parent_scope_path.clone(),
            },
        )?;
        let FunctionOrConstBody::Const(output) = output else {
            bail!(ErrorLevel::Detailed, "expected const");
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
            expression: self
                .expression
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynConst {
    Regular(syn::ItemConst),
    Impl(syn::ImplItemConst),
    Trait(syn::TraitItemConst),
    /// Discriminant of an enum variant (`Variant = expr`). It is not a `const` item, but
    /// it is analyzed and evaluated exactly like one.
    Discriminant(syn::Variant),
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
            SynConst::Discriminant(item) => {
                item.discriminant.as_ref().map(|(_eq, expr)| expr)
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstAnalysisInput {
    #[serde(with = "serde_rc")]
    pub syn_repr: Arc<SynConst>,
    pub impl_or_trait_generics: Option<TypeParameters>,
    pub type_: Type,
    pub parent_scope_path: ScopePath,
}
