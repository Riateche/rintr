//! Namespace items and definitions.

mod bounds;
mod const_;
mod enum_;
mod fields;
mod function;
mod generic_param;
mod impl_;
mod method;
mod static_;
mod struct_;
mod trait_;
mod trait_impl;

use {
    crate::{Error, context::InterpreterContext, namespace::Visibility, type_::Type},
    anyhow::Context,
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::Ident,
};
#[expect(unused_imports)]
pub use {
    bounds::{Bound, Bounds},
    const_::{ConstDefinition, ConstItem, ConstItemKind},
    enum_::{
        EnumDefinition, EnumItem, EnumVariantDefinition, EnumVariantItem, EnumVariantValueItem,
    },
    fields::{FieldDefinition, FieldsDefinitionKind},
    function::{FunctionDefinition, FunctionImplementation, FunctionItem},
    generic_param::{GenericParams, GenericTypeParameter},
    impl_::{Impl, ResolvedImpl},
    method::MethodDefinition,
    static_::StaticItem,
    struct_::{StructDefinition, StructItem, StructValueItem},
    trait_::{
        TraitDefinition, TraitImplItem, TraitImplItemDefinition, TraitImplItemInfo,
        TraitImplItemKind, TraitInstance, TraitItem, TraitPath,
    },
    trait_impl::{ResolvedTraitImpl, TraitImpl},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InherentImplItemInfo {
    /// Keep error for better error reporting.
    pub visibility: Result<Visibility, Error>,
    pub ident: Ident,
    pub self_type: Type,
    pub impl_generics: Vec<GenericTypeParameter>,
    pub kind: InherentImplItemKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InherentImplItem {
    pub visibility: Result<Visibility, Error>,
    pub ident: Ident,
    pub self_type: Type,
    pub impl_generics: Vec<GenericTypeParameter>,
    pub kind: InherentImplItemKind,
    pub impl_: Impl,
}

impl InherentImplItem {
    pub fn description_for_error(&self) -> String {
        match &self.kind {
            InherentImplItemKind::Method => format!("method `{}`", self.ident),
            InherentImplItemKind::Const => format!("const `{}`", self.ident),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InherentImplItemKind {
    Method,
    Const,
}

#[derive(Debug, Clone, From)]
pub enum ImplItem {
    Inherent(InherentImplItem),
    Trait(TraitImplItem),
}

impl ImplItem {
    pub fn ident(&self) -> &Ident {
        match self {
            ImplItem::Inherent(item) => &item.ident,
            ImplItem::Trait(item) => &item.ident,
        }
    }

    pub fn impl_generics(&self) -> &[GenericTypeParameter] {
        match self {
            ImplItem::Inherent(item) => &item.impl_generics,
            ImplItem::Trait(item) => item.trait_impl.generics(),
        }
    }

    pub fn resolved(&self, context: &InterpreterContext) -> anyhow::Result<ImplItemDefinition> {
        match self {
            ImplItem::Inherent(item) => match item.impl_.resolved(context)?.item(&item.ident)? {
                ImplItemDefinition::Method(item) => Ok(item.clone().into()),
                ImplItemDefinition::Const(item) => Ok(item.clone().into()),
            },
            ImplItem::Trait(item) => match item.trait_impl.resolved(context)?.item(&item.ident)? {
                TraitImplItemDefinition::Method(item) => Ok(item.clone().into()),
                TraitImplItemDefinition::Const(item) => Ok(item.clone().into()),
            },
        }
    }
}

#[derive(Debug, Clone, From)]
pub enum FoundAssociatedItem {
    Inherent(InherentImplItem),
    Trait(TraitImplItemDefinition),
}

impl FoundAssociatedItem {
    pub fn ident(&self) -> &Ident {
        match self {
            Self::Inherent(item) => &item.ident,
            Self::Trait(item) => item.ident(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, From)]
pub enum ImplItemDefinition {
    Method(MethodDefinition),
    Const(ConstDefinition),
}

impl ImplItemDefinition {
    pub fn ident(&self) -> &Ident {
        match self {
            ImplItemDefinition::Method(item) => item.ident(),
            ImplItemDefinition::Const(item) => item.ident(),
        }
    }

    pub fn as_method(&self) -> Option<&MethodDefinition> {
        if let Self::Method(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_method_mut(&mut self) -> Option<&mut MethodDefinition> {
        if let Self::Method(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn impl_generics(&self) -> anyhow::Result<&GenericParams> {
        match self {
            ImplItemDefinition::Method(item) => item
                .as_function()
                .impl_or_trait_generics()
                .context("missing impl generics for method"),
            ImplItemDefinition::Const(item) => item
                .impl_or_trait_generics()
                .context("missing impl generics for const"),
        }
    }

    /// Returns `true` if the impl item definition is [`Method`].
    ///
    /// [`Method`]: ImplItemDefinition::Method
    #[must_use]
    pub fn is_method(&self) -> bool {
        matches!(self, Self::Method(..))
    }

    pub fn instantiate_impl(
        &self,
        mapping: &IndexMap<GenericTypeParameter, Type>,
        context: &InterpreterContext,
        span: &Span,
    ) -> anyhow::Result<Self> {
        match self {
            Self::Method(definition) => Ok(Self::Method(
                definition.instantiate_impl(mapping, context, span)?,
            )),
            Self::Const(definition) => Ok(Self::Const(
                definition.instantiate_impl(mapping, context, span)?,
            )),
        }
    }

    pub fn description_for_error(&self) -> String {
        match self {
            Self::Method(item) => format!("method `{}`", item.ident()),
            Self::Const(item) => format!("const `{}`", item.ident()),
        }
    }
}
