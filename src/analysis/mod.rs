#![allow(dead_code, clippy::large_enum_variant)]

//! Goals of analysis:
//!
//! * Resolve all paths, including functions, struct/variant constructors, impl items, etc.
//! * Resolve method calls.
//! * Resolve all type parameters.
//! * [later] Resolve value semantics.
//! * [later] Resolve drops.

mod expression;
mod pattern;

use {
    crate::{
        analysis::{expression::Expression, pattern::Pattern},
        definitions::{ConstDefinition, EnumVariantDefinition, StructDefinition, TraitInstance},
        type_::Type,
    },
    std::sync::Arc,
    syn::{Ident, Token},
};

pub struct ParameterDependentConst {
    self_type: Type,
    trait_: TraitInstance,
    ident: Ident,
    type_: Type,
    // TODO: item that can substitute params and provides output type.
}

pub enum StructOrVariantDefinition {
    Struct(StructDefinition),
    Variant(EnumVariantDefinition),
}

pub struct ParameterDependentMethod {
    self_type: Type,
    trait_: TraitInstance,
    ident: Ident,
    // TODO: item that can substitute params and provides argument types and output type.
}

pub enum ConstValue {
    Resolved(ConstDefinition),
    ParameterDependent(Box<ParameterDependentConst>),
}

pub struct Literal {
    // TODO: add "unknown integer type" and "unknown float type" variants to `Type`.
    pub type_: Type,
    pub syn_repr: syn::Lit,
}

pub struct Local {
    pub pattern: Pattern,
    pub type_ascription: Option<Type>,
    pub init_value: Option<Expression>,
    pub diverge: Option<Expression>,
    pub syn_repr: syn::Local,
}

pub struct LocalBindingIdent(Arc<Ident>);

pub enum Statement {
    Local(Box<Local>),
    Expr(Box<Expression>, Option<Token![;]>),
}

pub struct Block {
    pub statements: Vec<Statement>,
    pub syn_repr: syn::Block,
}
