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

pub use self::function::{FunctionAnalysisInput, FunctionBody, SynFn, resolve_function};

use {
    crate::{
        analysis::{expression::Expression, function::FunctionAnalysisContext, pattern::Pattern},
        bail,
        context::InterpreterContext,
        definitions::{
            EnumVariantDefinition, FieldsDefinitionKind, StructDefinition, TraitInstance,
            TypeParameters,
        },
        error::{Error, ErrorId, ErrorLevel, Result, unsupported},
        type_::{FloatType, IntegerType, NumericType, Type},
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        borrow::Cow,
        hash::{Hash, Hasher},
        iter::once,
        sync::Arc,
    },
    syn::{Ident, Token, spanned::Spanned},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParameterDependentConst {
    self_type: Type,
    trait_: TraitInstance,
    ident: Ident,
    type_: Type,
    // TODO: item that can substitute params and provides output type.
}

impl ParameterDependentConst {
    pub fn new(self_type: Type, trait_: TraitInstance, ident: Ident, type_: Type) -> Self {
        Self {
            self_type,
            trait_,
            ident,
            type_,
        }
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            self_type: self
                .self_type
                .substitute_params(context, span, mapping, error_level)?,
            trait_: self
                .trait_
                .substitute_params(context, span, mapping, error_level)?,
            ident: self.ident.clone(),
            type_: self
                .type_
                .substitute_params(context, span, mapping, error_level)?,
        })
    }

    pub fn ident(&self) -> &Ident {
        &self.ident
    }
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum StructOrVariantDefinition {
    Struct(StructDefinition),
    Variant(EnumVariantDefinition),
}

impl StructOrVariantDefinition {
    pub fn as_type(&self) -> Type {
        match &self {
            StructOrVariantDefinition::Struct(definition) => {
                Type::Struct(definition.as_type().clone())
            }
            StructOrVariantDefinition::Variant(definition) => {
                Type::Enum(definition.enum_().as_type().clone())
            }
        }
    }

    pub fn description_for_error(&self) -> String {
        match self {
            StructOrVariantDefinition::Struct(item) => format!("struct `{}`", item.type_scope()),
            StructOrVariantDefinition::Variant(item) => item.description_for_error(),
        }
    }

    pub fn fields(&self) -> &FieldsDefinitionKind {
        match self {
            StructOrVariantDefinition::Struct(definition) => definition.fields(),
            StructOrVariantDefinition::Variant(definition) => definition.fields(),
        }
    }

    pub fn type_params(&self) -> &TypeParameters {
        match self {
            StructOrVariantDefinition::Struct(definition) => definition.type_params(),
            StructOrVariantDefinition::Variant(definition) => definition.enum_().type_params(),
        }
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        match self {
            StructOrVariantDefinition::Struct(definition) => definition
                .substitute_params(context, span, mapping, error_level)
                .map(Self::from),
            StructOrVariantDefinition::Variant(definition) => definition
                .substitute_params(context, span, mapping, error_level)
                .map(Self::from),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParameterDependentMethod {
    self_type: Type,
    trait_: TraitInstance,
    ident: Ident,
    // TODO: item that can substitute params and provides argument types and output type.
}

impl ParameterDependentMethod {
    pub fn new(self_type: Type, trait_: TraitInstance, ident: Ident) -> Self {
        Self {
            self_type,
            trait_,
            ident,
        }
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            self_type: self
                .self_type
                .substitute_params(context, span, mapping, error_level)?,
            trait_: self
                .trait_
                .substitute_params(context, span, mapping, error_level)?,
            ident: self.ident.clone(),
        })
    }

    pub fn ident(&self) -> &Ident {
        &self.ident
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Literal {
    pub type_: Type,
    pub syn_repr: syn::Lit,
}

impl Literal {
    pub fn new(syn_repr: syn::Lit, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        let type_ = match &syn_repr {
            syn::Lit::Str(_) => Type::Str,
            syn::Lit::ByteStr(_) | syn::Lit::CStr(_) => {
                bail!(unsupported(&syn_repr, "literal", context.error_level))
            }
            syn::Lit::Byte(_) => Type::Numeric(NumericType::Integer(IntegerType::U8)),
            syn::Lit::Char(_) => Type::CHAR,
            syn::Lit::Int(literal) => match literal.suffix() {
                "i8" => Type::Numeric(NumericType::Integer(IntegerType::I8)),
                "i16" => Type::Numeric(NumericType::Integer(IntegerType::I16)),
                "i32" => Type::Numeric(NumericType::Integer(IntegerType::I32)),
                "i64" => Type::Numeric(NumericType::Integer(IntegerType::I64)),
                "i128" => Type::Numeric(NumericType::Integer(IntegerType::I128)),
                "isize" => Type::Numeric(NumericType::Integer(IntegerType::ISize)),
                "u8" => Type::Numeric(NumericType::Integer(IntegerType::U8)),
                "u16" => Type::Numeric(NumericType::Integer(IntegerType::U16)),
                "u32" => Type::Numeric(NumericType::Integer(IntegerType::U32)),
                "u64" => Type::Numeric(NumericType::Integer(IntegerType::U64)),
                "u128" => Type::Numeric(NumericType::Integer(IntegerType::U128)),
                "usize" => Type::Numeric(NumericType::Integer(IntegerType::USize)),
                "" => Type::Numeric(NumericType::UnknownInteger(context.create_unknown_type())),
                unknown => bail!(Error::new(
                    ErrorId::InvalidLiteralSuffix,
                    &literal,
                    format!("invalid suffix `{unknown}` for number literal"),
                    "invalid suffix",
                    context.error_level,
                )),
            },
            syn::Lit::Float(literal) => match literal.suffix() {
                "f16" => Type::Numeric(NumericType::Float(FloatType::F16)),
                "f32" => Type::Numeric(NumericType::Float(FloatType::F32)),
                "f64" => Type::Numeric(NumericType::Float(FloatType::F64)),
                "f128" => Type::Numeric(NumericType::Float(FloatType::F128)),
                "" => Type::Numeric(NumericType::UnknownFloat(context.create_unknown_type())),
                unknown => bail!(Error::new(
                    ErrorId::InvalidLiteralSuffix,
                    &literal,
                    format!("invalid suffix `{unknown}` for number literal"),
                    "invalid suffix",
                    context.error_level,
                )),
            },
            syn::Lit::Bool(_) => Type::BOOL,
            syn::Lit::Verbatim(_) | _ => {
                bail!(unsupported(&syn_repr, "literal", context.error_level))
            }
        };
        Ok(Self { type_, syn_repr })
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            type_: self
                .type_
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LocalInitValue {
    Expression(Expression),
    Argument(usize),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Local {
    pub pattern: Pattern,
    pub type_ascription: Option<Type>,
    pub init_value: Option<LocalInitValue>,
    pub diverge: Option<Expression>,
    pub syn_repr: SynLocalOrArg,
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynLocalOrArg {
    Local(syn::Local),
    Arg(syn::PatType),
}

impl SynLocalOrArg {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynLocalOrArg::Local(local) => local.span(),
            SynLocalOrArg::Arg(pat_type) => pat_type.span(),
        }
    }
}

impl Local {
    pub fn new(syn_repr: syn::Local, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        let (pattern, type_ascription) = if let syn::Pat::Type(pat_type) = &syn_repr.pat {
            let type_ = context.parse_type(&pat_type.ty)?;
            ((*pat_type.pat).clone(), Some(type_))
        } else {
            (syn_repr.pat.clone(), None)
        };
        Ok(Self {
            pattern: Pattern::new(pattern, context)?,
            type_ascription,
            init_value: syn_repr
                .init
                .as_ref()
                .map(|init| Expression::new((*init.expr).clone(), context))
                .transpose()?
                .map(LocalInitValue::Expression),
            diverge: syn_repr
                .init
                .as_ref()
                .and_then(|init| init.diverge.as_ref())
                .map(|(_, expr)| Expression::new((**expr).clone(), context))
                .transpose()?,
            syn_repr: syn_repr.into(),
        })
    }

    pub fn resolve(&mut self, context: &mut FunctionAnalysisContext<'_>) -> Result<()> {
        if let Some(type_ascription) = &mut self.type_ascription {
            *type_ascription = type_ascription.substitute_params(
                context.interpreter,
                &self.syn_repr.span(),
                context.current_type_substitutions,
                context.error_level,
            )?;
        }
        if let Some(LocalInitValue::Expression(init_value)) = &mut self.init_value {
            init_value.resolve(context)?;
        }
        self.pattern.resolve(context)?;
        if let Some(LocalInitValue::Expression(init_value)) = &self.init_value {
            context.equalize_types(
                &self.pattern.type_,
                &self.pattern.syn_repr.span(),
                init_value.type_(),
                Some(&init_value.syn_repr.span()),
            )?;
        }
        if let Some(type_ascription) = &self.type_ascription {
            // TODO: fetch type ascription span
            context.equalize_types(
                &self.pattern.type_,
                &self.pattern.syn_repr.span(),
                type_ascription,
                None,
            )?;
        }
        if let Some(diverge) = &mut self.diverge {
            diverge.resolve(context)?;
            // TODO: enforce that it diverges
        }
        Ok(())
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            pattern: self
                .pattern
                .substitute_params(context, span, mapping, error_level)?,
            type_ascription: self
                .type_ascription
                .as_ref()
                .map(|type_| type_.substitute_params(context, span, mapping, error_level))
                .transpose()?,
            init_value: self
                .init_value
                .as_ref()
                .map(|value| match value {
                    LocalInitValue::Expression(expression) => Ok(LocalInitValue::Expression(
                        expression.substitute_params(context, span, mapping, error_level)?,
                    )),
                    LocalInitValue::Argument(pos) => Ok(LocalInitValue::Argument(*pos)),
                })
                .transpose()?,
            diverge: self
                .diverge
                .as_ref()
                .map(|diverge| diverge.substitute_params(context, span, mapping, error_level))
                .transpose()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}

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
}

impl PartialEq<Ident> for LocalBindingIdent {
    fn eq(&self, other: &Ident) -> bool {
        &*self.0 == other
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Statement {
    Local(Box<Local>),
    Expr(Box<Expression>, Option<Token![;]>),
}

impl Statement {
    fn new(
        syn_repr: syn::Stmt,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Option<Statement>> {
        match syn_repr {
            syn::Stmt::Local(local) => Ok(Some(Self::Local(Box::new(Local::new(local, context)?)))),
            syn::Stmt::Item(_) => Ok(None),
            syn::Stmt::Macro(_) => {
                // TODO: reject macros at this stage
                Ok(None)
            }
            syn::Stmt::Expr(expr, semi) => Ok(Some(Self::Expr(
                Box::new(Expression::new(expr, context)?),
                semi,
            ))),
        }
    }

    /// Returns `true` if the statement is [`Expr`].
    ///
    /// [`Expr`]: Statement::Expr
    #[must_use]
    pub fn is_expr(&self) -> bool {
        matches!(self, Self::Expr(..))
    }

    /// Returns `true` if the statement is [`Local`].
    ///
    /// [`Local`]: Statement::Local
    #[must_use]
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local(..))
    }

    pub fn as_expr(&self) -> Option<(&Expression, Option<&Token![;]>)> {
        match self {
            Statement::Local(_) => None,
            Statement::Expr(expression, semi) => Some((expression, semi.as_ref())),
        }
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(match self {
            Statement::Local(local) => Statement::Local(Box::new(local.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?)),
            Statement::Expr(expression, semi) => Statement::Expr(
                Box::new(expression.substitute_params(context, span, mapping, error_level)?),
                semi.clone(),
            ),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Block {
    pub statements: Vec<Statement>,
    pub syn_repr: syn::Block,
}

impl Block {
    pub fn new(syn_repr: syn::Block, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        let mut statements = Vec::new();
        for statement in &syn_repr.stmts {
            if let Some(statement) = Statement::new(statement.clone(), context)? {
                statements.push(statement);
            }
        }
        Ok(Self {
            statements,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        require_return_type: Option<(&Type, &Span)>,
    ) -> Result<()> {
        for statement in &mut self.statements {
            match statement {
                Statement::Local(local) => {
                    local.resolve(context)?;
                }
                Statement::Expr(expression, _semi) => {
                    expression.resolve(context)?;
                }
            }
        }
        if let Some((return_type, return_type_span)) = require_return_type {
            for (type_, span) in self.returned_types() {
                context.equalize_types(&type_, &span, return_type, Some(return_type_span))?;
            }
        }
        Ok(())
    }

    pub fn last_expr_type(&self) -> (Type, Span) {
        self.statements
            .iter()
            .rev()
            .find_map(|s| s.as_expr())
            .filter(|(_expr, semi)| semi.is_none())
            .map(|(expr, _semi)| (expr.type_().clone(), expr.syn_repr.span().into_owned()))
            .unwrap_or_else(|| (Type::UNIT, self.syn_repr.brace_token.span.close()))
    }

    pub fn returned_types(&self) -> impl Iterator<Item = (Type, Span)> {
        // TODO: add output type of any matching break/return expression inside the block.
        once(self.last_expr_type())
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        // Walking the whole statement tree would rebuild it unchanged.
        if mapping.is_empty() {
            return Ok(self.clone());
        }
        Ok(Self {
            statements: self
                .statements
                .iter()
                .map(|statement| statement.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
