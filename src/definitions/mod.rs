//! Namespace items and definitions.

mod const_;
mod enum_;
mod fields;
mod function;
mod generic_param;
mod method;
mod static_;
mod struct_;

#[expect(unused_imports)]
pub use {
    const_::{ConstDefinition, ConstItem},
    enum_::{
        EnumDefinition, EnumItem, EnumVariantDefinition, EnumVariantItem, EnumVariantValueItem,
    },
    fields::{FieldDefinition, FieldsDefinitionKind},
    function::{FunctionDefinition, FunctionImplementation, FunctionItem},
    generic_param::GenericTypeParameter,
    method::{Method, MethodItem},
    static_::StaticItem,
    struct_::{StructDefinition, StructItem, StructValueItem},
};
