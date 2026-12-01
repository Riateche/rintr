use {
    super::path::resolve_pattern_path,
    crate::{
        bail,
        builtins::with_integer_type,
        definitions::{ConstDefinition, SubstitutionContext},
        error::{Context, Error, ErrorId, ErrorLevel, Result, unsupported},
        execution::{ExecutionContext, MemoryLoad, MemoryRef, Rvalue},
        path_resolver::ValueDefinition,
        type_::{FloatType, NumericType, Type},
        type_check::{LocalId, context::AnalysisContext, literal::Literal},
    },
    proc_macro2::Span,
    quote::ToTokens,
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

/// `a..=b`, `a..b`, `a..`, `..=b` or `..b`.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct RangePattern {
    pub start: Option<RangeBound>,
    pub end: Option<RangeBound>,
    /// Whether a value equal to `end` matches: `..=` rather than `..`.
    pub is_inclusive: bool,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::PatRange>,
}

/// One end of a range pattern.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RangeBound {
    pub kind: RangeBoundKind,
    pub span: Span,
    /// The local holding the value to compare against, once lowering has materialized it.
    /// See [`LiteralPattern::value`](super::literal::LiteralPattern::value).
    pub value: Option<LocalId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum RangeBoundKind {
    /// A literal, with its sign if it has one: `-1` is a literal here, not a negation.
    Literal(Literal),
    Const(ConstDefinition),
}

impl RangePattern {
    pub fn new(syn_repr: syn::PatRange, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let start = match &syn_repr.start {
            Some(start) => Some(RangeBound::new(start, context)?),
            None => None,
        };
        let end = match &syn_repr.end {
            Some(end) => Some(RangeBound::new(end, context)?),
            None => None,
        };
        Ok(Self {
            start,
            end,
            is_inclusive: matches!(syn_repr.limits, syn::RangeLimits::Closed(_)),
            syn_repr: Arc::new(syn_repr),
        })
    }

    pub fn bounds(&self) -> impl Iterator<Item = &RangeBound> {
        self.start.iter().chain(&self.end)
    }

    pub fn bounds_mut(&mut self) -> impl Iterator<Item = &mut RangeBound> {
        self.start.iter_mut().chain(&mut self.end)
    }

    /// Whether `value`, of type `value_type`, is within the range.
    ///
    /// The comparison is the one of the type, which is why the type is needed: the order
    /// of the bytes is not the order of the values.
    pub fn match_value(
        &self,
        value: &MemoryRef,
        value_type: &Type,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        let start = match &self.start {
            Some(bound) => Some(bound.memory(context)?),
            None => None,
        };
        let end = match &self.end {
            Some(bound) => Some(bound.memory(context)?),
            None => None,
        };
        let (start, end) = (start.as_ref(), end.as_ref());
        match value_type {
            Type::Numeric(NumericType::Integer(type_)) => {
                with_integer_type!(type_, |T| self.contains::<T>(value, start, end))
            }
            // A `char` is ordered by code point, which is `u32` order over the same bytes.
            Type::Numeric(NumericType::Char) => self.contains::<u32>(value, start, end),
            Type::Numeric(NumericType::Float(FloatType::F32)) => {
                self.contains::<f32>(value, start, end)
            }
            Type::Numeric(NumericType::Float(FloatType::F64)) => {
                self.contains::<f64>(value, start, end)
            }
            _ => bail!(unsupported(
                &self.syn_repr,
                format_args!("range pattern for `{value_type}`"),
                context.error_level
            )),
        }
    }

    fn contains<T: MemoryLoad + PartialOrd>(
        &self,
        value: &MemoryRef,
        start: Option<&MemoryRef>,
        end: Option<&MemoryRef>,
    ) -> Result<bool> {
        let value = value.load_value::<T>()?;
        if let Some(start) = start
            && value < start.load_value::<T>()?
        {
            return Ok(false);
        }
        if let Some(end) = end {
            let end = end.load_value::<T>()?;
            let is_within = if self.is_inclusive {
                value <= end
            } else {
                value < end
            };
            if !is_within {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            start: self
                .start
                .as_ref()
                .map(|start| start.substitute_params(context))
                .transpose()?,
            end: self
                .end
                .as_ref()
                .map(|end| end.substitute_params(context))
                .transpose()?,
            is_inclusive: self.is_inclusive,
            syn_repr: self.syn_repr.clone(),
        })
    }
}

impl RangeBound {
    fn new(syn_repr: &syn::Expr, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let kind = match syn_repr {
            syn::Expr::Lit(expr) => {
                RangeBoundKind::Literal(Literal::new(expr.lit.clone(), context)?)
            }
            syn::Expr::Unary(syn::ExprUnary {
                op: syn::UnOp::Neg(_),
                expr,
                ..
            }) => {
                let syn::Expr::Lit(_) = &**expr else {
                    bail!(unsupported(
                        syn_repr,
                        "range pattern bound",
                        context.error_level
                    ));
                };
                // `syn` reads a minus sign followed by a number as one negative literal.
                let literal =
                    syn::parse2::<syn::Lit>(syn_repr.to_token_stream()).map_err(|_| {
                        Error::new(
                            ErrorId::InvalidPattern,
                            syn_repr,
                            "only a numeric literal can be negated in a range pattern",
                            "not a valid range bound",
                            context.error_level,
                        )
                    })?;
                RangeBoundKind::Literal(Literal::new(literal, context)?)
            }
            syn::Expr::Path(expr) => match resolve_pattern_path(expr, context)? {
                ValueDefinition::Const(definition) => RangeBoundKind::Const(definition),
                _ => bail!(Error::new(
                    ErrorId::InvalidPattern,
                    syn_repr,
                    "expected a literal or a constant as a range pattern bound",
                    "not a valid range bound",
                    context.error_level,
                )),
            },
            _ => bail!(unsupported(
                syn_repr,
                "range pattern bound",
                context.error_level
            )),
        };
        Ok(Self {
            kind,
            span: syn_repr.span().into_owned(),
            value: None,
        })
    }

    /// Report a bound written with a minus sign whose type, `type_`, has no negative
    /// values. Nothing is reported while the type is not known to be such a type.
    pub fn ensure_sign_fits(&self, type_: &Type, error_level: ErrorLevel) -> Result<()> {
        let RangeBoundKind::Literal(literal) = &self.kind else {
            return Ok(());
        };
        let syn::Lit::Int(integer) = &literal.syn_repr else {
            return Ok(());
        };
        if !integer.base10_digits().starts_with('-') {
            return Ok(());
        }
        if let Type::Numeric(NumericType::Integer(integer_type)) = type_
            && !integer_type.is_signed()
        {
            bail!(Error::new(
                ErrorId::MissingOperatorTraitImplementation,
                &self.span,
                format!("cannot apply unary operator `-` to type `{type_}`"),
                "this type has no negative values",
                error_level,
            ));
        }
        Ok(())
    }

    /// The type of the bound as written, and what computes its value.
    pub fn rvalue(&self) -> (Type, Rvalue) {
        match &self.kind {
            RangeBoundKind::Literal(literal) => (
                literal.type_.clone(),
                Rvalue::Literal(literal.syn_repr.clone()),
            ),
            RangeBoundKind::Const(definition) => (
                definition.type_().clone(),
                Rvalue::Const(definition.clone()),
            ),
        }
    }

    fn memory(&self, context: &mut ExecutionContext<'_, '_>) -> Result<MemoryRef> {
        let local = self
            .value
            .as_ref()
            .context(context.error_level, "range pattern was not lowered")?;
        context.frame.local_memory(local)
    }

    fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            kind: match &self.kind {
                RangeBoundKind::Literal(literal) => {
                    RangeBoundKind::Literal(literal.substitute_params(context)?)
                }
                RangeBoundKind::Const(definition) => {
                    RangeBoundKind::Const(definition.substitute_params(context)?)
                }
            },
            span: self.span.clone(),
            value: self.value.clone(),
        })
    }
}
