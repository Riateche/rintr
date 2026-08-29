use {
    crate::{
        analysis::{
            LocalBindingIdent, PopulateStackSpaceContext, context::AnalysisContext,
            expression::Expression, pattern::Pattern,
        },
        bail,
        context::InterpreterContext,
        error::{Error, ErrorId, ErrorLevel, Result, unsupported},
        execution::{ExecutionContext, ExpressionOutput},
        pass_control_flow,
        type_::Type,
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::borrow::Cow,
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LocalInitValue {
    Expression(Expression),
    Argument(usize),
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynLocalOrArg {
    Local(syn::Local),
    Arg(syn::PatType),
    Receiver(syn::Receiver),
    Temporary(syn::Expr),
}

impl SynLocalOrArg {
    fn span(&self) -> Cow<'_, Span> {
        match self {
            SynLocalOrArg::Local(local) => local.span(),
            SynLocalOrArg::Arg(pat_type) => pat_type.span(),
            SynLocalOrArg::Receiver(receiver) => receiver.span(),
            SynLocalOrArg::Temporary(expr) => expr.span(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Local {
    pub pattern: Pattern,
    pub type_ascription: Option<Type>,
    pub init_value: Option<LocalInitValue>,
    pub diverge: Option<Expression>,
    pub syn_repr: SynLocalOrArg,
}

impl Local {
    pub fn new(syn_repr: syn::Local, context: &mut AnalysisContext<'_>) -> Result<Self> {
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

    pub fn new_temporary(ident: LocalBindingIdent, expression: Expression) -> Self {
        Self {
            pattern: Pattern::new_temporary_binding(
                ident,
                expression.type_.clone(),
                expression.syn_repr.clone(),
            ),
            type_ascription: Some(expression.type_.clone()),
            syn_repr: SynLocalOrArg::Temporary(expression.syn_repr.clone()),
            init_value: Some(LocalInitValue::Expression(expression)),
            diverge: None,
        }
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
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

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let value = match &self.init_value {
            Some(LocalInitValue::Expression(expression)) => {
                pass_control_flow!(expression.execute(context)?)
            }
            // Arguments are bound by position; `call_function` put them in the frame.
            Some(LocalInitValue::Argument(position)) => context.frame.argument(*position)?.clone(),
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
                &self.pattern.syn_repr.span(),
                "refutable pattern in local binding",
                "provided value did not match the pattern",
                context.error_level,
            ));
        };
        pass_control_flow!(diverge.execute(context)?);
        bail!(Error::new(
            ErrorId::NonDivergingElse,
            &self.pattern.syn_repr.span(),
            "`else` clause of `let...else` does not diverge",
            "expected this block to diverge",
            context.error_level,
        ));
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

    pub fn try_for_each_expression<F>(&mut self, f: &mut F) -> Result<()>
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

    pub fn pattern(&self) -> &Pattern {
        &self.pattern
    }
}
