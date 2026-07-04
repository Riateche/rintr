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

#[expect(unused_imports)]
pub use {
    const_::{ConstDefinition, ConstItem},
    enum_::{
        EnumDefinition, EnumItem, EnumVariantDefinition, EnumVariantItem, EnumVariantValueItem,
    },
    fields::{FieldDefinition, FieldsDefinitionKind},
    function::{FunctionDefinition, FunctionImplementation, FunctionItem},
    generic_param::GenericTypeParameter,
    method::{MethodDefinition, MethodItem},
    static_::StaticItem,
    struct_::{StructDefinition, StructItem, StructValueItem},
    trait_::{ResolvedTraitImpl, TraitDefinition, TraitImpl, TraitItem, TraitPath},
};
