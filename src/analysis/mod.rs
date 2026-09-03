#![allow(clippy::large_enum_variant)]

//! Goals of analysis:
//!
//! * Resolve all paths, including functions, struct/variant constructors, impl items, etc.
//! * Resolve method calls.
//! * Resolve all type parameters.
//! * (later) Resolve value semantics.
//! * (later) Resolve drops.

mod block;
mod const_;
mod context;
mod expression;
mod function;
mod literal;
mod local;
mod lower;
mod pattern;
mod resolver;
mod statement;

pub use self::{
    const_::{ConstAnalysisInput, ConstBody, SynConst},
    context::type_substitutions,
    expression::MacroKind,
    function::{FunctionAnalysisInput, FunctionBody, SynFn},
    literal::Literal,
    pattern::Pattern,
};

use {
    crate::{
        analysis::{block::Block, expression::Expression},
        definitions::{TypeParameter, TypeParameters},
        error::{ErrorLevel, Result},
        scopes::Definitions,
        type_::{Type, UnknownType},
    },
    derive_more::From,
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        borrow::Cow,
        fmt::Display,
        hash::{Hash, Hasher},
        ops::Range,
        sync::Arc,
    },
    syn::{Ident, spanned::Spanned},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalBindingIdent(#[serde(with = "serde_rc")] Arc<Ident>);

impl PartialEq for LocalBindingIdent {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for LocalBindingIdent {}

impl Hash for LocalBindingIdent {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl LocalBindingIdent {
    pub fn new(ident: Ident) -> Self {
        Self(Arc::new(ident))
    }

    pub fn span(&self) -> Cow<'_, Span> {
        self.0.span()
    }

    // Used by the executable representation's formatter, which nothing calls yet.
    #[allow(dead_code)]
    /// The source name this binding was introduced under.
    ///
    /// Not unique within a body -- shadowing and separate blocks reuse names freely -- so it
    /// is for display only. Identity is the `Arc`'s address.
    pub fn ident(&self) -> &Ident {
        &self.0
    }
}

impl PartialEq<Ident> for LocalBindingIdent {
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
    pub fn as_mut(&mut self) -> BlockOrExpressionRefMut<'_> {
        match self {
            BlockOrExpression::Block(block) => BlockOrExpressionRefMut::Block(block),
            BlockOrExpression::Expression(expression) => {
                BlockOrExpressionRefMut::Expression(expression)
            }
        }
    }
}

#[derive(Debug, From)]
enum BlockOrExpressionRefMut<'a> {
    Block(&'a mut Block),
    Expression(&'a mut Expression),
}

impl<'a> BlockOrExpressionRefMut<'a> {
    pub fn populate_stack_space(
        &mut self,
        context: &mut PopulateStackSpaceContext<'_>,
    ) -> Result<()> {
        match self {
            BlockOrExpressionRefMut::Block(block) => block.populate_stack_space(context),
            BlockOrExpressionRefMut::Expression(expression) => {
                expression.populate_stack_space(context)
            }
        }
    }
}

fn missing_fields_error_text<T: Display>(missing: &[T]) -> String {
    if missing.len() > 3 {
        let first_three = format!("`{}`", missing[..3].iter().format(", "));
        format!(
            "fields {} and {} other field{}",
            first_three,
            missing.len() - 3,
            (missing.len() - 3) > 1
        )
    } else if missing.len() > 1 {
        let except_last = format!("`{}`", missing[..missing.len() - 1].iter().format(", "));
        format!("fields {} and {}", except_last, missing.last().unwrap())
    } else {
        format!("field `{}`", missing[0])
    }
}

fn member_text(member: &syn::Member) -> String {
    match member {
        syn::Member::Named(ident) => ident.to_string(),
        syn::Member::Unnamed(index) => index.index.to_string(),
    }
}

pub fn insert_unknowns_mapping(
    params: &TypeParameters,
    known_params: &[TypeParameter],
    next_unknown_type_id: &mut u64,
) -> IndexMap<Type, Type> {
    let mut mapping = IndexMap::new();
    for (param, value) in params.params().iter().zip(params.values()) {
        let placeholder = if let Some(value_param) = value.as_generic_parameter() {
            if value_param == param {
                // The parameter was never instantiated.
                param
            } else if !known_params.contains(value_param) {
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
        } else if value == &Type::Infer {
            // The parameter was never instantiated.
            param
        } else {
            // Param is already set to a known type,
            // so we don't need to map it to an unknown.
            continue;
        };
        let key = Type::GenericParameter(placeholder.clone());
        if mapping.contains_key(&key) {
            continue;
        }
        let new_unknown_type = UnknownType::new(*next_unknown_type_id);
        *next_unknown_type_id += 1;
        mapping.insert(key, new_unknown_type.into());
    }
    mapping
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StackFrameSizeInfo {
    pub locals: IndexMap<LocalBindingIdent, Range<usize>>,
    pub stack_frame_size: usize,
}

pub struct PopulateStackSpaceContext<'a> {
    pub interpreter: Definitions<'a>,
    #[allow(dead_code)]
    pub error_level: ErrorLevel,
    pub current_index: usize,
}

impl<'a> PopulateStackSpaceContext<'a> {
    pub fn reserve(&mut self, size: usize) -> Range<usize> {
        let range = self.current_index..self.current_index + size;
        self.current_index = range.end;
        range
    }
}

fn populate_stack_space<'a>(
    context: Definitions<'_>,
    locals: &IndexMap<LocalBindingIdent, Type>,
    body: impl Into<BlockOrExpressionRefMut<'a>>,
    error_level: ErrorLevel,
) -> Result<StackFrameSizeInfo> {
    let mut body = body.into();
    let mut local_sizes = IndexMap::new();
    let mut context = PopulateStackSpaceContext {
        interpreter: context,
        error_level,
        current_index: 0,
    };
    for (ident, type_) in locals {
        let size = type_.byte_size(context.interpreter, &ident.span())?;
        local_sizes.insert(ident.clone(), context.reserve(size));
    }
    body.populate_stack_space(&mut context)?;

    Ok(StackFrameSizeInfo {
        locals: local_sizes,
        stack_frame_size: context.current_index,
    })
}
