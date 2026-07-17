//! Namespace items and definitions.

mod bounds;
mod const_;
mod enum_;
mod fields;
mod function;
mod generic_param;
mod method;
mod static_;
mod struct_;
mod trait_;

use {
    crate::{namespace::Visibility, type_::Type},
    derive_more::From,
    serde::{Deserialize, Serialize},
    syn::Ident,
};
#[expect(unused_imports)]
pub use {
    const_::{ConstDefinition, ConstItem, ConstItemKind},
    enum_::{
        EnumDefinition, EnumItem, EnumVariantDefinition, EnumVariantItem, EnumVariantValueItem,
    },
    fields::{FieldDefinition, FieldsDefinitionKind},
    function::{FunctionDefinition, FunctionImplementation, FunctionItem},
    generic_param::GenericTypeParameter,
    method::{MethodDefinition, MethodItem},
    static_::StaticItem,
    struct_::{StructDefinition, StructItem, StructValueItem},
    trait_::{
        ResolvedTraitImpl, TraitDefinition, TraitImpl, TraitImplItem, TraitImplItemDefinition,
        TraitImplItemInfo, TraitImplItemKind, TraitInstance, TraitItem, TraitPath,
    },
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InherentImplItem {
    pub visibility: Visibility,
    pub self_type: Type,
    pub impl_generics: Vec<GenericTypeParameter>,
    pub kind: InherentImplItemKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InherentImplItemKind {
    Method(MethodItem),
    Const(ConstItem),
}

impl InherentImplItemKind {
    pub fn ident(&self) -> &Ident {
        match self {
            InherentImplItemKind::Method(item) => item.ident(),
            InherentImplItemKind::Const(item) => item.ident(),
        }
    }

    pub fn as_method(&self) -> Option<&MethodItem> {
        if let Self::Method(v) = self {
            Some(v)
        } else {
            None
        }
    }

    #[expect(dead_code)]
    pub fn as_const(&self) -> Option<&ConstItem> {
        if let Self::Const(v) = self {
            Some(v)
        } else {
            None
        }
    }

    /// Returns `true` if the impl item kind is [`Method`].
    ///
    /// [`Method`]: ImplItemKind::Method
    #[must_use]
    #[expect(dead_code)]
    pub fn is_method(&self) -> bool {
        matches!(self, Self::Method(..))
    }
}

#[derive(Debug, Clone, From)]
pub enum ImplItem {
    Inherent(InherentImplItem),
    Trait(TraitImplItem),
}

impl ImplItem {
    pub fn ident(&self) -> &Ident {
        match self {
            ImplItem::Inherent(item) => item.kind.ident(),
            ImplItem::Trait(item) => &item.ident,
        }
    }

    pub fn impl_generics(&self) -> &[GenericTypeParameter] {
        match self {
            ImplItem::Inherent(item) => &item.impl_generics,
            ImplItem::Trait(item) => item.trait_impl.generics(),
        }
    }
}

#[derive(Debug, Clone, From)]
pub enum FoundAssociatedItem {
    Inherent(InherentImplItem),
    Trait(TraitImplItem),
    InstantiatedMethod(MethodDefinition),
}

impl FoundAssociatedItem {
    pub fn ident(&self) -> &Ident {
        match self {
            Self::Inherent(item) => item.kind.ident(),
            Self::Trait(item) => &item.ident,
            Self::InstantiatedMethod(item) => item.ident(),
        }
    }
}

impl From<ImplItem> for FoundAssociatedItem {
    fn from(value: ImplItem) -> Self {
        match value {
            ImplItem::Inherent(item) => Self::Inherent(item),
            ImplItem::Trait(item) => Self::Trait(item),
        }
    }
}
