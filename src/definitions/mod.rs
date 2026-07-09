//! Namespace items and definitions.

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
    trait_::{ResolvedTraitImpl, TraitDefinition, TraitImpl, TraitInstance, TraitItem, TraitPath},
};

#[derive(Debug, Serialize, Deserialize)]
pub struct ImplItem {
    pub visibility: Visibility,
    pub self_type: Type,
    pub kind: ImplItemKind,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum ImplItemKind {
    Method(MethodItem),
    Const(ConstItem),
}

impl ImplItemKind {
    pub fn ident(&self) -> &Ident {
        match self {
            ImplItemKind::Method(item) => item.ident(),
            ImplItemKind::Const(item) => item.ident(),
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
}
