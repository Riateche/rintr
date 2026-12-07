use {
    crate::{
        Error, ErrorId, ErrorLevel, PackageId, Result, ScopePath, bail,
        definitions::{
            Knowns, ParamMapping,
            parameter::const_expr::{
                evaluate_const_item_as_const_param, evaluate_non_trivial_const_param_expr,
            },
        },
        ensure,
        execution::MemoryRef,
        packages::Definitions,
        path_resolver::{PathContext, ResolutionContext, ValueDefinition},
        type_::{IntegerType, IntegerValue, Type, TypeParseContext, syn_type_to_type},
        type_check::UnknownFactory,
    },
    derive_more::From,
    serde::{Deserialize, Serialize},
    std::{
        fmt::{self, Display, Formatter},
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(derive_more::Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ConstParameterInner {
    /// Scope in which the type parameter is declared. It can be any of:
    /// struct, enum, impl, fn, trait, type alias, associated type.
    declaration_scope_path: ScopePath,
    ident: Ident,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    type_: Arc<syn::Type>,
    /// Default value provided at declaration, e.g. `trait Add<Rhs = Self>`.
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    default: Option<Arc<syn::Expr>>,
}

/// Generic type parameter, typically declared in the angle brackets (e.g. `impl<T>`).
///
/// `TypeParameter` represents any type parameter introduced in scope, such as
/// `fn x<T>()`, `enum<T> {}`, `impl<T>`, etc. Type parameters cannot be used in
/// imports.
///
/// Each trait has an implicit `Self` type parameter (also represented by a `TypeParameter` value).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstParameter(#[serde(with = "serde_rc")] Arc<ConstParameterInner>);

impl ConstParameter {
    pub fn new(
        declaration_scope_path: ScopePath,
        ident: Ident,
        type_: syn::Type,
        default: Option<syn::Expr>,
    ) -> Self {
        Self(Arc::new(ConstParameterInner {
            declaration_scope_path,
            ident,
            type_: Arc::new(type_),
            default: default.map(Arc::new),
        }))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    #[allow(dead_code)]
    pub fn type_(&self) -> &syn::Type {
        &self.0.type_
    }

    pub fn parse_type(
        &self,
        context: Definitions<'_>,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<Type> {
        syn_type_to_type(
            context,
            self.declaration_scope_path(),
            &self.0.type_,
            PathContext::Regular,
            knowns,
            &mut TypeParseContext::default(),
            error_level,
        )
    }

    pub fn declaration_scope_path(&self) -> &ScopePath {
        &self.0.declaration_scope_path
    }

    pub fn default(&self) -> Option<&Arc<syn::Expr>> {
        self.0.default.as_ref()
    }

    #[allow(dead_code)]
    pub fn description_for_error(&self) -> String {
        format!("const parameter `{}`", self.ident())
    }

    #[allow(dead_code)]
    pub fn owner_package(&self) -> &PackageId {
        self.declaration_scope_path().package_id()
    }
}

impl PartialEq for ConstParameter {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for ConstParameter {}
impl Hash for ConstParameter {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, From, Serialize, Deserialize)]
pub enum ConstParameterValue {
    Integer(IntegerValue),
    Bool(bool),
    Char(char),
    Param(ConstParameter),
    Infer,
    Unknown(UnknownConstParamValue),
}

impl Display for ConstParameterValue {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            ConstParameterValue::Integer(value) => write!(f, "{value}"),
            ConstParameterValue::Bool(value) => write!(f, "{value}"),
            ConstParameterValue::Char(value) => write!(f, "{value:?}"),
            ConstParameterValue::Param(value) => write!(f, "{}", value.ident()),
            ConstParameterValue::Infer => write!(f, "_"),
            ConstParameterValue::Unknown(unknown) => write!(f, "_unknown{}_", unknown.id()),
        }
    }
}

impl ConstParameterValue {
    pub fn from_usize(value: usize) -> ConstParameterValue {
        ConstParameterValue::Integer(IntegerValue::USize(value))
    }

    /// Returns `true` if the const parameter value is [`Integer`].
    ///
    /// [`Integer`]: ConstParameterValue::Integer
    #[must_use]
    #[allow(dead_code)]
    pub fn is_integer(&self) -> bool {
        matches!(self, Self::Integer(..))
    }

    /// Returns `true` if the const parameter value is [`Param`].
    ///
    /// [`Param`]: ConstParameterValue::Param
    #[must_use]
    pub fn is_param(&self) -> bool {
        matches!(self, Self::Param(..))
    }

    pub fn has_unknowns(&self) -> bool {
        match self {
            ConstParameterValue::Integer(_)
            | ConstParameterValue::Bool(_)
            | ConstParameterValue::Char(_)
            | ConstParameterValue::Param(_) => false,
            ConstParameterValue::Infer | ConstParameterValue::Unknown(_) => true,
        }
    }

    pub fn substitute_params(&self, mapping: &ParamMapping) -> Self {
        if let Some(mapped) = mapping.consts.get(self) {
            mapped.clone()
        } else {
            self.clone()
        }
    }

    /// Returns `true` if the const parameter value is [`Infer`].
    ///
    /// [`Infer`]: ConstParameterValue::Infer
    #[must_use]
    pub fn is_infer(&self) -> bool {
        matches!(self, Self::Infer)
    }

    /// The value as a `usize`, when it is an usize integer.
    pub fn as_usize(&self) -> Option<usize> {
        match self {
            ConstParameterValue::Integer(value) => value.as_usize(),
            ConstParameterValue::Bool(_)
            | ConstParameterValue::Char(_)
            | ConstParameterValue::Param(_)
            | ConstParameterValue::Infer
            | ConstParameterValue::Unknown(_) => None,
        }
    }

    pub fn store(&self, memory: &MemoryRef) -> Result<()> {
        match self {
            ConstParameterValue::Integer(value) => value.store(memory),
            ConstParameterValue::Bool(value) => memory.store_value(value),
            ConstParameterValue::Char(value) => memory.store_value(value),
            ConstParameterValue::Param(_)
            | ConstParameterValue::Infer
            | ConstParameterValue::Unknown(_) => bail!(
                ErrorLevel::Detailed,
                "invalid const param value at execution time: {:?}",
                self
            ),
        }
    }

    /// Returns `true` if the const parameter value is [`Unknown`].
    ///
    /// [`Unknown`]: ConstParameterValue::Unknown
    #[must_use]
    pub fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown(..))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnknownConstParamValue(u64);

impl UnknownConstParamValue {
    pub fn new(id: u64) -> Self {
        Self(id)
    }

    pub fn id(self) -> u64 {
        self.0
    }
}

/// Simplify const argument representation.
///
/// `(E)`, a `None`-delimited group, and `{ E }` -- the braces a const generic argument
/// outside a bare path has to be written in -- all mean `E`. Both
/// [`evaluate_const_param_expr`] and the scope-initialization pass that builds these
/// expressions' bodies simplify them here, so the two agree on which expression is the const.
///
/// A block that is anything more than one tail expression is left alone: it is a const body
/// in its own right, with a scope and possibly items in it.
pub fn unwrap_const_arg_expr(expr: &syn::Expr) -> &syn::Expr {
    match expr {
        syn::Expr::Group(expr) => unwrap_const_arg_expr(&expr.expr),
        syn::Expr::Paren(expr) => unwrap_const_arg_expr(&expr.expr),
        syn::Expr::Block(block) => match &block.block.stmts[..] {
            [syn::Stmt::Expr(inner, None)] => unwrap_const_arg_expr(inner),
            _ => expr,
        },
        _ => expr,
    }
}

pub fn evaluate_const_param_expr_from_syn_type(
    context: Definitions<'_>,
    parent_scope_path: &ScopePath,
    expr: &syn::Type,
    type_: &Type,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<ConstParameterValue> {
    match expr {
        syn::Type::Path(expr) => {
            let expr = syn::Expr::Path(syn::ExprPath {
                attrs: Vec::new(),
                qself: expr.qself.clone(),
                path: expr.path.clone(),
            });
            evaluate_const_param_expr(
                context,
                parent_scope_path,
                &expr,
                type_,
                knowns,
                error_level,
            )
        }
        // `S<_>` parses as a type rather than as a const argument, so the inferred
        // placeholder has to be recognized here as well as in `evaluate_const_param_expr`.
        syn::Type::Infer(_) => Ok(ConstParameterValue::Infer),
        _ => bail!(Error::new(
            ErrorId::InvalidConstParameterValue,
            expr,
            "invalid const parameter value",
            "not allowed",
            error_level
        )),
    }
}

pub fn evaluate_const_param_expr(
    context: Definitions<'_>,
    parent_scope_path: &ScopePath,
    expr: &syn::Expr,
    type_: &Type,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<ConstParameterValue> {
    match expr {
        syn::Expr::Group(expr) => evaluate_const_param_expr(
            context,
            parent_scope_path,
            &expr.expr,
            type_,
            knowns,
            error_level,
        ),
        syn::Expr::Block(block) => {
            if let [syn::Stmt::Expr(inner_expr, semi)] = &block.block.stmts[..] {
                if semi.is_some() {
                    bail!(Error::new(
                        ErrorId::TypeMismatch,
                        block,
                        format!("expected type `{}`, provided `()`", type_),
                        "type mismatch",
                        error_level
                    ));
                }
                evaluate_const_param_expr(
                    context,
                    parent_scope_path,
                    inner_expr,
                    type_,
                    knowns,
                    error_level,
                )
            } else {
                // More than one statement, so the block is a const body in its own right,
                // with a scope and possibly items in it.
                evaluate_non_trivial_const_param_expr(
                    context,
                    parent_scope_path,
                    expr,
                    type_,
                    knowns,
                    error_level,
                )
            }
        }
        syn::Expr::Infer(_) => Ok(ConstParameterValue::Infer),
        syn::Expr::Lit(expr) => match &expr.lit {
            syn::Lit::Byte(literal) => {
                ensure!(
                    type_ == &Type::U8,
                    Error::new(
                        ErrorId::TypeMismatch,
                        expr,
                        format!("expected type `{}`, provided `u8`", type_),
                        "type mismatch",
                        error_level
                    )
                );
                Ok(ConstParameterValue::Integer(IntegerValue::U8(
                    literal.value(),
                )))
            }
            syn::Lit::Char(literal) => {
                ensure!(
                    type_ == &Type::CHAR,
                    Error::new(
                        ErrorId::TypeMismatch,
                        expr,
                        format!("expected type `{}`, provided `char`", type_),
                        "type mismatch",
                        error_level
                    )
                );
                Ok(ConstParameterValue::Char(literal.value()))
            }
            syn::Lit::Int(literal) => {
                parse_int_literal(literal, type_, error_level).map(ConstParameterValue::Integer)
            }
            syn::Lit::Bool(literal) => {
                ensure!(
                    type_ == &Type::BOOL,
                    Error::new(
                        ErrorId::TypeMismatch,
                        expr,
                        format!("expected type `{}`, provided `bool`", type_),
                        "type mismatch",
                        error_level
                    )
                );
                Ok(ConstParameterValue::Bool(literal.value()))
            }
            _ => bail!(Error::new(
                ErrorId::InvalidConstParameterValue,
                expr,
                "invalid const parameter value",
                "not allowed",
                error_level
            )),
        },
        syn::Expr::Paren(expr) => evaluate_const_param_expr(
            context,
            parent_scope_path,
            &expr.expr,
            type_,
            knowns,
            error_level,
        ),
        syn::Expr::Path(expr) => {
            let resolved = ResolutionContext {
                definitions: context,
                scope_path: parent_scope_path,
                knowns,
                error_level,
            }
            .resolve_path_as_value_definition(
                expr.qself.as_ref(),
                &expr.path,
                &mut UnknownFactory::new(),
            )?;
            match resolved {
                ValueDefinition::ConstParameter(param) => Ok(param.into()),
                // A named const is already evaluable on its own, with its own memo, so it
                // does not need a body of its own analyzed around it.
                ValueDefinition::Const(definition) => evaluate_const_item_as_const_param(
                    context,
                    &definition,
                    expr,
                    type_,
                    error_level,
                ),
                _ => bail!(Error::new(
                    ErrorId::InvalidConstParameterValue,
                    expr,
                    "invalid const parameter value",
                    "not allowed",
                    error_level
                )),
            }
        }
        // Everything else is an expression that has to be run.
        _ => evaluate_non_trivial_const_param_expr(
            context,
            parent_scope_path,
            expr,
            type_,
            knowns,
            error_level,
        ),
    }
}

fn parse_int_literal(
    literal: &syn::LitInt,
    type_: &Type,
    error_level: ErrorLevel,
) -> Result<IntegerValue> {
    let Some(type_) = type_.as_numeric().and_then(|t| t.as_integer()) else {
        bail!(Error::new(
            ErrorId::TypeMismatch,
            literal,
            format!("expected type `{}`, provided integer", type_),
            "type mismatch",
            error_level
        ));
    };

    if !literal.suffix().is_empty() {
        let expected_suffix = match type_ {
            IntegerType::I8 => "i8",
            IntegerType::I16 => "i16",
            IntegerType::I32 => "i32",
            IntegerType::I64 => "i64",
            IntegerType::I128 => "i128",
            IntegerType::U8 => "u8",
            IntegerType::U16 => "u16",
            IntegerType::U32 => "u32",
            IntegerType::U64 => "u64",
            IntegerType::U128 => "u128",
            IntegerType::ISize => "isize",
            IntegerType::USize => "usize",
        };
        if literal.suffix() != expected_suffix {
            bail!(Error::new(
                ErrorId::TypeMismatch,
                literal,
                format!("expected type `{}`, provided `{}`", type_, literal.suffix()),
                "type mismatch",
                error_level
            ));
        }
    }

    let value: Result<IntegerValue, _> = match type_ {
        IntegerType::I8 => literal.base10_parse::<i8>().map(Into::into),
        IntegerType::I16 => literal.base10_parse::<i16>().map(Into::into),
        IntegerType::I32 => literal.base10_parse::<i32>().map(Into::into),
        IntegerType::I64 => literal.base10_parse::<i64>().map(Into::into),
        IntegerType::I128 => literal.base10_parse::<i128>().map(Into::into),
        IntegerType::U8 => literal.base10_parse::<u8>().map(Into::into),
        IntegerType::U16 => literal.base10_parse::<u16>().map(Into::into),
        IntegerType::U32 => literal.base10_parse::<u32>().map(Into::into),
        IntegerType::U64 => literal.base10_parse::<u64>().map(Into::into),
        IntegerType::U128 => literal.base10_parse::<u128>().map(Into::into),
        IntegerType::ISize => literal.base10_parse::<isize>().map(Into::into),
        IntegerType::USize => literal.base10_parse::<usize>().map(Into::into),
    };

    value.map_err(|_| {
        Error::new(
            ErrorId::InvalidLiteral,
            literal,
            format!("invalid literal for integer type `{}`", type_),
            "invalid literal",
            error_level,
        )
    })
}
