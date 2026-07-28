#![allow(dead_code, clippy::large_enum_variant)]

//! Goals of analysis:
//!
//! * Resolve all paths, including functions, struct/variant constructors, impl items, etc.
//! * Resolve method calls.
//! * Resolve all type parameters.
//! * [later] Resolve value semantics.
//! * [later] Resolve drops.

mod expression;
mod function;
mod pattern;

use {
    crate::{
        analysis::{expression::Expression, pattern::Pattern},
        definitions::{
            ConstDefinition, EnumVariantDefinition, StructDefinition, TraitInstance, TypeParameter,
        },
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

impl Literal {
    pub fn new(syn_repr: syn::Lit) -> Self {
        Self {
            // TODO
            type_: Type::UNIT,
            syn_repr,
        }
    }
}

pub struct Local {
    pub pattern: Pattern,
    pub type_ascription: Option<Type>,
    pub init_value: Option<Expression>,
    pub diverge: Option<Expression>,
    pub syn_repr: syn::Local,
}

impl Local {
    pub fn new(syn_repr: syn::Local) -> Self {
        // TODO: extract type asciption from pattern
        Self {
            pattern: Pattern::new(syn_repr.pat.clone()),
            type_ascription: None,
            init_value: syn_repr
                .init
                .as_ref()
                .map(|init| Expression::new((*init.expr).clone())),
            diverge: syn_repr
                .init
                .as_ref()
                .and_then(|init| init.diverge.as_ref())
                .map(|(_, expr)| Expression::new((**expr).clone())),
            syn_repr,
        }
    }
}

pub struct LocalBindingIdent(Arc<Ident>);

pub enum Statement {
    Local(Box<Local>),
    Expr(Box<Expression>, Option<Token![;]>),
}

impl Statement {
    fn new(syn_repr: syn::Stmt) -> Option<Statement> {
        match syn_repr {
            syn::Stmt::Local(local) => Some(Self::Local(Box::new(Local::new(local)))),
            syn::Stmt::Item(_) | syn::Stmt::Macro(_) => None,
            syn::Stmt::Expr(expr, semi) => Some(Self::Expr(Box::new(Expression::new(expr)), semi)),
        }
    }
}

pub struct Block {
    pub statements: Vec<Statement>,
    pub syn_repr: syn::Block,
}

impl Block {
    pub fn new(syn_repr: syn::Block) -> Self {
        Self {
            statements: syn_repr
                .stmts
                .iter()
                .cloned()
                .filter_map(Statement::new)
                .collect(),
            syn_repr,
        }
    }
}
