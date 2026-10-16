#![allow(clippy::large_enum_variant)]

//! Goals of analysis:
//!
//! * Resolve all paths, including functions, struct/variant constructors, impl items, etc.
//! * Resolve method calls.
//! * Resolve all type parameters.
//! * (later) Resolve move semantics.
//!
//! Temporaries, output places and drops are not analysis's job: they are decided by
//! [lowering](crate::analysis::lower), which turns the result of this stage into the
//! representation execution runs on.

mod binding;
mod block;
mod const_;
mod context;
mod expression;
mod function;
mod init_flags;
mod label;
mod literal;
mod local;
mod lower;
mod pattern;
mod resolver;
mod statement;

pub use self::{
    binding::{Binding, BindingFrameKind, BindingFrames},
    const_::{ConstAnalysisInput, ConstBody, SynConst},
    context::{UnknownFactory, const_substitutions, type_substitutions},
    expression::{CastAction, MacroKind, NumberSource, NumberTarget},
    function::{FunctionAnalysisInput, FunctionBody, SynFn},
    init_flags::collect_init_flags,
    label::Label,
    literal::Literal,
    pattern::Pattern,
};

use {
    crate::{
        Result,
        definitions::{ParamMapping, Parameter, ParameterValue, Parameters},
        type_check::{block::Block, expression::Expression},
    },
    derive_more::From,
    itertools::Itertools,
    serde::{Deserialize, Serialize},
    std::{
        fmt::Display,
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

/// Unique identifier of an explicit or generated binding.
///
/// Compared by pointer identity, so shadowed bindings and generated temporaries never
/// collide, and -- unlike a byte range -- it survives substitution unchanged. That is what
/// lets a place mean the same thing in the generic body and in every instantiation of it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalId(#[serde(with = "serde_rc")] Arc<Ident>);

impl PartialEq for LocalId {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for LocalId {}

impl Hash for LocalId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl LocalId {
    pub fn new(ident: Ident) -> Self {
        Self(Arc::new(ident))
    }

    /// The source name this binding was introduced under.
    ///
    /// Not unique within a body -- shadowing and separate blocks reuse names freely -- so it
    /// is for display only. Identity is the `Arc`'s address.
    pub fn ident(&self) -> &Ident {
        &self.0
    }
}

impl PartialEq<Ident> for LocalId {
    fn eq(&self, other: &Ident) -> bool {
        &*self.0 == other
    }
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
enum BlockOrExpression {
    Block(Block),
    Expression(Expression),
}

impl BlockOrExpression {
    pub fn visit_expressions_mut(
        &mut self,
        visitor: &mut impl FnMut(&mut Expression) -> Result<()>,
    ) -> Result<()> {
        match self {
            BlockOrExpression::Block(block) => block.visit_expressions_mut(visitor),
            BlockOrExpression::Expression(expression) => expression.visit_expressions_mut(visitor),
        }
    }

    #[allow(dead_code)]
    pub fn visit_blocks(&self, visitor: &mut impl FnMut(&Block) -> Result<()>) -> Result<()> {
        match self {
            BlockOrExpression::Block(block) => block.visit_blocks(visitor),
            BlockOrExpression::Expression(expression) => expression.visit_blocks(visitor),
        }
    }

    #[allow(dead_code)]
    pub fn visit_blocks_mut(
        &mut self,
        visitor: &mut impl FnMut(&mut Block) -> Result<()>,
    ) -> Result<()> {
        match self {
            BlockOrExpression::Block(block) => block.visit_blocks_mut(visitor),
            BlockOrExpression::Expression(expression) => expression.visit_blocks_mut(visitor),
        }
    }
}

fn missing_fields_error_text<T: Display>(missing: &[T]) -> String {
    let quoted = missing
        .iter()
        .map(|field| format!("`{field}`"))
        .collect_vec();
    if quoted.len() > 3 {
        let rest = quoted.len() - 3;
        format!(
            "fields {} and {} other field{}",
            quoted[..3].iter().format(", "),
            rest,
            if rest > 1 { "s" } else { "" },
        )
    } else if quoted.len() > 1 {
        format!(
            "fields {} and {}",
            quoted[..quoted.len() - 1].iter().format(", "),
            quoted.last().unwrap(),
        )
    } else {
        format!("field {}", quoted[0])
    }
}

fn member_text(member: &syn::Member) -> String {
    match member {
        syn::Member::Named(ident) => ident.to_string(),
        syn::Member::Unnamed(index) => index.index.to_string(),
    }
}

pub fn insert_unknowns_mapping(
    params: &Parameters,
    known_params: &[Parameter],
    unknown_factory: &mut UnknownFactory,
) -> ParamMapping {
    let mut mapping = ParamMapping::new();
    for (param, value) in params.pairs() {
        let key = if let Some(value_param) = value.to_param() {
            if &value_param == param {
                if known_params.contains(param) {
                    // The parameter is one of the parameters being analysed here, so it is
                    // already pinned: `Self::N` inside a trait's default method names *this*
                    // `Self`, not a fresh one to infer.
                    continue;
                }
                // The parameter was never instantiated.
                param.clone()
            } else if !known_params.contains(&value_param) {
                // The parameter was instantiated with a parameter declared elsewhere.
                // That happens when a path resolves an item through a type that still
                // carries its own parameters: `S::new` instantiates the `impl<T>`
                // parameter with `S`'s `T`. Neither is in scope here, so from this use
                // site it's just another type to infer.
                value_param
            } else {
                // Param is already set to a known param.
                continue;
            }
        } else if value.is_infer() {
            // The parameter was never instantiated.
            param.clone()
        } else {
            // Param is already set to a known type,
            // so we don't need to map it to an unknown.
            continue;
        };

        if mapping.has_param(&key) {
            continue;
        }
        match key {
            Parameter::Type(key) => {
                let new_unknown_type = unknown_factory.create_unknown_type();
                mapping.insert_param_mapping(
                    key.into(),
                    ParameterValue::Type(new_unknown_type.into()),
                );
            }
            Parameter::Const(key) => {
                let new_unknown_value = unknown_factory.create_unknown_const();
                mapping.insert_const_mapping(key.into(), new_unknown_value.into());
            }
        }
    }
    mapping
}
