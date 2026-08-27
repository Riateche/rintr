#![allow(clippy::large_enum_variant)]

//! Goals of analysis:
//!
//! * Resolve all paths, including functions, struct/variant constructors, impl items, etc.
//! * Resolve method calls.
//! * Resolve all type parameters.
//! * (later) Resolve value semantics.
//! * (later) Resolve drops.

mod const_;
mod context;
mod expression;
mod function;
mod pattern;
mod resolver;

pub use self::{
    const_::{ConstAnalysisInput, ConstBody, SynConst},
    context::type_substitutions,
    function::{FunctionAnalysisInput, FunctionBody, SynFn},
};

use {
    crate::{
        analysis::{context::AnalysisContext, expression::Expression, pattern::Pattern},
        bail,
        context::InterpreterContext,
        definitions::{TypeParameter, TypeParameters},
        error::{Error, ErrorId, ErrorLevel, Result, unsupported},
        execution::{
            ExecutionContext, ExpressionOutput, ExpressionOutput2, MemoryRef, MemoryStore,
        },
        pass_control_flow, pass_control_flow2,
        type_::{FloatType, IntegerType, NumericType, Type, UnknownType},
        value::{Value, ValueBox},
    },
    derive_more::From,
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    quote::ToTokens,
    serde::{Deserialize, Serialize},
    std::{
        borrow::Cow,
        fmt::Display,
        hash::{Hash, Hasher},
        iter::once,
        ops::Range,
        str::FromStr,
        sync::Arc,
    },
    syn::{Ident, Token, spanned::Spanned},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Literal {
    type_: Type,
    syn_repr: syn::Lit,
}

impl Literal {
    fn new(syn_repr: syn::Lit, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let type_ = match &syn_repr {
            syn::Lit::Str(_) => Type::new_ref(Type::Str),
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

    fn substitute_params(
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

    /// Build the value this literal denotes.
    ///
    /// The type was settled during analysis, so unlike the old executor this never has
    /// to guess what an unsuffixed literal means.
    fn value(&self, error_level: ErrorLevel) -> Result<ValueBox> {
        fn parse<T>(literal: &impl LitBase10, error_level: ErrorLevel) -> Result<ValueBox>
        where
            T: FromStr + Value,
            <T as FromStr>::Err: Display,
        {
            let value: T = literal.base10_parse().map_err(|error| {
                Error::new(
                    ErrorId::InvalidLiteral,
                    literal.spanned(),
                    error.to_string(),
                    "parse error",
                    error_level,
                )
            })?;
            Ok(ValueBox::new(value))
        }

        match (&self.type_, &self.syn_repr) {
            (Type::Numeric(NumericType::Integer(type_)), syn::Lit::Int(literal)) => match type_ {
                IntegerType::I8 => parse::<i8>(literal, error_level),
                IntegerType::I16 => parse::<i16>(literal, error_level),
                IntegerType::I32 => parse::<i32>(literal, error_level),
                IntegerType::I64 => parse::<i64>(literal, error_level),
                IntegerType::I128 => parse::<i128>(literal, error_level),
                IntegerType::ISize => parse::<isize>(literal, error_level),
                IntegerType::U8 => parse::<u8>(literal, error_level),
                IntegerType::U16 => parse::<u16>(literal, error_level),
                IntegerType::U32 => parse::<u32>(literal, error_level),
                IntegerType::U64 => parse::<u64>(literal, error_level),
                IntegerType::U128 => parse::<u128>(literal, error_level),
                IntegerType::USize => parse::<usize>(literal, error_level),
            },
            (Type::Numeric(NumericType::Float(type_)), syn::Lit::Float(literal)) => match type_ {
                FloatType::F32 => parse::<f32>(literal, error_level),
                FloatType::F64 => parse::<f64>(literal, error_level),
                FloatType::F16 | FloatType::F128 => {
                    bail!(unsupported(literal, "unstable float type", error_level))
                }
            },
            (_, syn::Lit::Byte(literal)) => Ok(ValueBox::new(literal.value())),
            (_, syn::Lit::Char(literal)) => Ok(ValueBox::new(literal.value())),
            (_, syn::Lit::Bool(literal)) => Ok(ValueBox::new(literal.value)),
            (_, syn::Lit::Str(literal)) => {
                bail!(unsupported(literal, "string literal", error_level))
            }
            _ => bail!(Error::new(
                ErrorId::Internal,
                &self.syn_repr,
                format!(
                    "literal `{}` does not match type `{}`",
                    self.syn_repr.to_token_stream(),
                    self.type_
                ),
                "type mismatch",
                error_level,
            )),
        }
    }

    /// Build the value this literal denotes.
    ///
    /// The type was settled during analysis, so unlike the old executor this never has
    /// to guess what an unsuffixed literal means.
    fn value2(&self, output_memory: &MemoryRef, error_level: ErrorLevel) -> Result<MemoryRef> {
        fn parse<T>(
            literal: &impl LitBase10,
            output_memory: &MemoryRef,
            error_level: ErrorLevel,
        ) -> Result<MemoryRef>
        where
            T: FromStr + MemoryStore,
            <T as FromStr>::Err: Display,
        {
            let value: T = literal.base10_parse().map_err(|error| {
                Error::new(
                    ErrorId::InvalidLiteral,
                    literal.spanned(),
                    error.to_string(),
                    "parse error",
                    error_level,
                )
            })?;
            output_memory.store_and_clone(&value)
        }

        match (&self.type_, &self.syn_repr) {
            (Type::Numeric(NumericType::Integer(type_)), syn::Lit::Int(literal)) => match type_ {
                IntegerType::I8 => parse::<i8>(literal, output_memory, error_level),
                IntegerType::I16 => parse::<i16>(literal, output_memory, error_level),
                IntegerType::I32 => parse::<i32>(literal, output_memory, error_level),
                IntegerType::I64 => parse::<i64>(literal, output_memory, error_level),
                IntegerType::I128 => parse::<i128>(literal, output_memory, error_level),
                IntegerType::ISize => parse::<isize>(literal, output_memory, error_level),
                IntegerType::U8 => parse::<u8>(literal, output_memory, error_level),
                IntegerType::U16 => parse::<u16>(literal, output_memory, error_level),
                IntegerType::U32 => parse::<u32>(literal, output_memory, error_level),
                IntegerType::U64 => parse::<u64>(literal, output_memory, error_level),
                IntegerType::U128 => parse::<u128>(literal, output_memory, error_level),
                IntegerType::USize => parse::<usize>(literal, output_memory, error_level),
            },
            (Type::Numeric(NumericType::Float(type_)), syn::Lit::Float(literal)) => match type_ {
                FloatType::F32 => parse::<f32>(literal, output_memory, error_level),
                FloatType::F64 => parse::<f64>(literal, output_memory, error_level),
                FloatType::F16 | FloatType::F128 => {
                    bail!(unsupported(literal, "unstable float type", error_level))
                }
            },
            (_, syn::Lit::Byte(literal)) => output_memory.store_and_clone(&literal.value()),
            (_, syn::Lit::Char(literal)) => output_memory.store_and_clone(&literal.value()),
            (_, syn::Lit::Bool(literal)) => output_memory.store_and_clone(&literal.value()),
            (_, syn::Lit::Str(literal)) => {
                bail!(unsupported(literal, "string literal", error_level))
            }
            _ => bail!(Error::new(
                ErrorId::Internal,
                &self.syn_repr,
                format!(
                    "literal `{}` does not match type `{}`",
                    self.syn_repr.to_token_stream(),
                    self.type_
                ),
                "type mismatch",
                error_level,
            )),
        }
    }
}

/// Lets [`Literal::value`] parse `LitInt` and `LitFloat` through one code path.
trait LitBase10 {
    fn base10_parse<T>(&self) -> std::result::Result<T, syn::Error>
    where
        T: FromStr,
        <T as FromStr>::Err: Display;

    fn spanned(&self) -> &impl Spanned;
}

impl LitBase10 for syn::LitInt {
    fn base10_parse<T>(&self) -> std::result::Result<T, syn::Error>
    where
        T: FromStr,
        <T as FromStr>::Err: Display,
    {
        self.base10_parse()
    }

    fn spanned(&self) -> &impl Spanned {
        self
    }
}

impl LitBase10 for syn::LitFloat {
    fn base10_parse<T>(&self) -> std::result::Result<T, syn::Error>
    where
        T: FromStr,
        <T as FromStr>::Err: Display,
    {
        self.base10_parse()
    }

    fn spanned(&self) -> &impl Spanned {
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum LocalInitValue {
    Expression(Expression),
    Argument(usize),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Local {
    pattern: Pattern,
    type_ascription: Option<Type>,
    init_value: Option<LocalInitValue>,
    diverge: Option<Expression>,
    syn_repr: SynLocalOrArg,
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
enum SynLocalOrArg {
    Local(syn::Local),
    Arg(syn::PatType),
    Receiver(syn::Receiver),
}

impl SynLocalOrArg {
    fn span(&self) -> Cow<'_, Span> {
        match self {
            SynLocalOrArg::Local(local) => local.span(),
            SynLocalOrArg::Arg(pat_type) => pat_type.span(),
            SynLocalOrArg::Receiver(receiver) => receiver.span(),
        }
    }
}

impl Local {
    fn new(syn_repr: syn::Local, context: &mut AnalysisContext<'_>) -> Result<Self> {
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

    fn resolve(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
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

    /// Bind this local's pattern to its initial value.
    ///
    /// The returned output is a unit value unless evaluating the initializer diverted
    /// control flow.
    fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let value = match &self.init_value {
            Some(LocalInitValue::Expression(expression)) => {
                pass_control_flow!(expression.execute(context)?)
            }
            // Arguments are bound by position; `call_function` put them in the frame.
            Some(LocalInitValue::Argument(position)) => {
                context.frame.argument(*position)?.clone_handle()
            }
            None => bail!(unsupported(
                &*self.syn_repr.span(),
                "non-initialized binding",
                context.error_level
            )),
        };

        if self.pattern.match_value(&value, context)? {
            return Ok(ExpressionOutput::unit());
        }

        let Some(diverge) = &self.diverge else {
            bail!(Error::new(
                ErrorId::NonExhaustivePatterns,
                &self.pattern.syn_repr,
                "refutable pattern in local binding",
                "provided value did not match the pattern",
                context.error_level,
            ));
        };
        let value = pass_control_flow!(diverge.execute(context)?);
        bail!(Error::new(
            ErrorId::NonDivergingElse,
            &self.pattern.syn_repr,
            "`else` clause of `let...else` does not diverge",
            format!(
                "expected `!`, found {}",
                value.type_().description_for_error()
            ),
            context.error_level,
        ));
    }

    fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        let value = match &self.init_value {
            Some(LocalInitValue::Expression(expression)) => {
                pass_control_flow2!(expression.execute2(context)?)
            }
            // Arguments are bound by position; `call_function` put them in the frame.
            Some(LocalInitValue::Argument(position)) => context.frame.argument2(*position)?.clone(),
            None => bail!(unsupported(
                &*self.syn_repr.span(),
                "non-initialized binding",
                context.error_level
            )),
        };

        if self.pattern.match_value2(&value, context)? {
            return Ok(ExpressionOutput2::unit());
        }

        let Some(diverge) = &self.diverge else {
            bail!(Error::new(
                ErrorId::NonExhaustivePatterns,
                &self.pattern.syn_repr,
                "refutable pattern in local binding",
                "provided value did not match the pattern",
                context.error_level,
            ));
        };
        pass_control_flow2!(diverge.execute2(context)?);
        bail!(Error::new(
            ErrorId::NonDivergingElse,
            &self.pattern.syn_repr,
            "`else` clause of `let...else` does not diverge",
            "expected this block to diverge",
            context.error_level,
        ));
    }

    fn substitute_params(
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

    fn try_for_each_expression<F>(&mut self, f: &mut F) -> Result<()>
    where
        F: FnMut(&mut Expression) -> Result<()>,
    {
        if let Some(init_value) = &mut self.init_value {
            match init_value {
                LocalInitValue::Expression(expression) => {
                    f(expression)?;
                }
                LocalInitValue::Argument(_) => {}
            }
        }
        if let Some(diverge) = &mut self.diverge {
            f(diverge)?;
        }
        Ok(())
    }

    pub fn populate_stack_space(
        &mut self,
        context: &mut PopulateStackSpaceContext<'_>,
    ) -> Result<()> {
        self.pattern.populate_stack_space(context)?;
        if let Some(init_value) = &mut self.init_value {
            match init_value {
                LocalInitValue::Expression(expression) => {
                    expression.populate_stack_space(context)?;
                }
                LocalInitValue::Argument(_) => {}
            }
        }
        if let Some(diverge) = &mut self.diverge {
            diverge.populate_stack_space(context)?;
        }
        Ok(())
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

    pub fn span(&self) -> Cow<'_, Span> {
        self.0.span()
    }
}

impl PartialEq<Ident> for LocalBindingIdent {
    fn eq(&self, other: &Ident) -> bool {
        &*self.0 == other
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum Statement {
    Local(Box<Local>),
    Expr(Box<Expression>, Option<Token![;]>),
}

impl Statement {
    fn new(syn_repr: syn::Stmt, context: &mut AnalysisContext<'_>) -> Result<Option<Statement>> {
        match syn_repr {
            syn::Stmt::Local(local) => Ok(Some(Self::Local(Box::new(Local::new(local, context)?)))),
            syn::Stmt::Item(_) => Ok(None),
            syn::Stmt::Macro(stmt_macro) => {
                // Macro statements are plain expression statements; the expression layer
                // is the only place that knows how to handle a macro invocation.
                let expr = syn::Expr::Macro(syn::ExprMacro {
                    attrs: stmt_macro.attrs.clone(),
                    mac: stmt_macro.mac.clone(),
                });
                Ok(Some(Self::Expr(
                    Box::new(Expression::new(expr, context)?),
                    stmt_macro.semi_token,
                )))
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
    #[allow(dead_code)]
    fn is_expr(&self) -> bool {
        matches!(self, Self::Expr(..))
    }

    /// Returns `true` if the statement is [`Local`].
    ///
    /// [`Local`]: Statement::Local
    #[must_use]
    #[allow(dead_code)]
    fn is_local(&self) -> bool {
        matches!(self, Self::Local(..))
    }

    fn as_expr(&self) -> Option<(&Expression, Option<&Token![;]>)> {
        match self {
            Statement::Local(_) => None,
            Statement::Expr(expression, semi) => Some((expression, semi.as_ref())),
        }
    }

    fn substitute_params(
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
struct Block {
    statements: Vec<Statement>,
    syn_repr: syn::Block,
}

impl Block {
    fn new(syn_repr: syn::Block, context: &mut AnalysisContext<'_>) -> Result<Self> {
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

    fn resolve(
        &mut self,
        context: &mut AnalysisContext<'_>,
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

    fn last_expr_type(&self) -> (Type, Span) {
        // A statement that diverges makes the rest of the block unreachable, so the
        // block produces no value of its own — `fn f() -> u32 { return 1; }` is not a
        // block of type `()`.
        if let Some((expr, _semi)) = self
            .statements
            .iter()
            .filter_map(|s| s.as_expr())
            .find(|(expr, _semi)| expr.type_().is_never())
        {
            return (Type::Never, expr.syn_repr.span().into_owned());
        }
        self.statements
            .iter()
            .rev()
            .find_map(|s| s.as_expr())
            .filter(|(_expr, semi)| semi.is_none())
            .map(|(expr, _semi)| (expr.type_().clone(), expr.syn_repr.span().into_owned()))
            .unwrap_or_else(|| (Type::UNIT, self.syn_repr.brace_token.span.close()))
    }

    fn returned_types(&self) -> impl Iterator<Item = (Type, Span)> {
        // TODO: add output type of any matching break/return expression inside the block.
        once(self.last_expr_type())
    }

    fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let result = self.execute_statements(context);
        // Locals go out of scope with the block. Dropping the frame's handles is what
        // releases the borrows they hold, so a `&mut` taken inside a block does not
        // outlive it, and a loop body starts each iteration with its locals unset.
        for statement in &self.statements {
            if let Statement::Local(local) = statement {
                local
                    .pattern
                    .for_each_binding(&mut |ident| context.frame.remove_local(ident));
            }
        }
        result
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        let result = self.execute_statements2(context);
        // Locals go out of scope with the block. Dropping the frame's handles is what
        // releases the borrows they hold, so a `&mut` taken inside a block does not
        // outlive it, and a loop body starts each iteration with its locals unset.
        for statement in &self.statements {
            if let Statement::Local(local) = statement {
                local
                    .pattern
                    .for_each_binding(&mut |ident| context.frame.remove_local(ident));
            }
        }
        result
    }

    fn execute_statements(
        &self,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<ExpressionOutput> {
        let mut result = ValueBox::unit();
        let last_index = self.statements.len().saturating_sub(1);
        for (index, statement) in self.statements.iter().enumerate() {
            let value = match statement {
                Statement::Local(local) => {
                    pass_control_flow!(local.execute(context)?);
                    ValueBox::unit()
                }
                Statement::Expr(expression, semi) => {
                    let value = pass_control_flow!(expression.execute(context)?);
                    if semi.is_none() {
                        value
                    } else {
                        ValueBox::unit()
                    }
                }
            };
            // Exiting early skips this, but then the whole frame is about to go away.
            context.frame.on_end_of_statement();
            if index == last_index {
                result = value;
            }
        }
        Ok(ExpressionOutput::Value(result))
    }

    fn execute_statements2(
        &self,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<ExpressionOutput2> {
        let mut result = MemoryRef::empty();
        let last_index = self.statements.len().saturating_sub(1);
        for (index, statement) in self.statements.iter().enumerate() {
            let value = match statement {
                Statement::Local(local) => {
                    pass_control_flow2!(local.execute2(context)?);
                    MemoryRef::empty()
                }
                Statement::Expr(expression, semi) => {
                    let value = pass_control_flow2!(expression.execute2(context)?);
                    if semi.is_none() {
                        value
                    } else {
                        MemoryRef::empty()
                    }
                }
            };
            // Exiting early skips this, but then the whole frame is about to go away.
            context.frame.on_end_of_statement();
            if index == last_index {
                result = value;
            }
        }
        Ok(ExpressionOutput2::Value(result))
    }

    fn substitute_params(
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

    fn try_for_each_expression<F>(&mut self, f: &mut F) -> Result<()>
    where
        F: FnMut(&mut Expression) -> Result<()>,
    {
        for statement in &mut self.statements {
            match statement {
                Statement::Local(local) => local.try_for_each_expression(f)?,
                Statement::Expr(expression, _) => expression.try_for_each_expression(f)?,
            }
        }
        Ok(())
    }

    pub fn populate_stack_space(
        &mut self,
        context: &mut PopulateStackSpaceContext<'_>,
    ) -> Result<()> {
        for statement in &mut self.statements {
            match statement {
                Statement::Local(local) => local.populate_stack_space(context)?,
                Statement::Expr(expression, _) => expression.populate_stack_space(context)?,
            }
        }
        Ok(())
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
    pub interpreter: &'a InterpreterContext,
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
    context: &InterpreterContext,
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
