use {
    crate::{
        analysis::{
            context::AnalysisContext, expression::Expression, local::Local, pattern::Pattern,
        },
        context::InterpreterContext,
        error::{Error, ErrorId, ErrorLevel, Result, ResultCollector},
        execution::{ExecutionContext, ExpressionOutput},
        pass_control_flow,
        scope_path::ScopePathComponent,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Box<Expression>>,
    pub body: Box<Expression>,
    pub syn_repr: syn::Arm,
}

impl MatchArm {
    pub fn new(syn_repr: syn::Arm, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut new_context = context.enter_scope(ScopePathComponent::match_arm(&syn_repr));

        let pattern = Pattern::new(syn_repr.pat.clone(), &mut new_context)?;
        let guard = syn_repr
            .guard
            .as_ref()
            .map(|(_, expr)| Expression::new((**expr).clone(), &mut new_context))
            .transpose()?
            .map(Box::new);
        let body = Box::new(Expression::new((*syn_repr.body).clone(), &mut new_context)?);
        Ok(Self {
            pattern,
            guard,
            body,
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let mut new_context = context.enter_scope(ScopePathComponent::match_arm(&self.syn_repr));
        results.add(self.pattern.resolve(&mut new_context));
        if let Some(guard) = &mut self.guard {
            results.add(guard.resolve(&mut new_context));
        }
        results.add(self.body.resolve(&mut new_context));
        results.into()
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
            guard: self
                .guard
                .as_ref()
                .map(|guard| guard.substitute_params(context, span, mapping, error_level))
                .transpose()?
                .map(Box::new),
            body: Box::new(
                self.body
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            syn_repr: self.syn_repr.clone(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchExpression {
    pub base: Box<Expression>,
    pub arms: Vec<MatchArm>,
    pub syn_repr: syn::ExprMatch,
}

impl MatchExpression {
    pub fn new(syn_repr: syn::ExprMatch, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            arms: syn_repr
                .arms
                .iter()
                .map(|element| MatchArm::new(element.clone(), context))
                .collect::<Result<_>>()?,
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.base.resolve(context));
        for arm in &mut self.arms {
            results.add(arm.resolve(context));
            results.add(context.equalize_types(
                &arm.pattern.type_,
                &arm.pattern.syn_repr.span(),
                &self.base.type_,
                Some(&self.base.syn_repr.span()),
            ));
            results.add(context.equalize_types(
                &arm.body.type_,
                &arm.body.syn_repr.span(),
                self_type,
                Some(&self.syn_repr.span()),
            ));
        }
        results.into()
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let value = pass_control_flow!(self.base.execute(context)?);
        for arm in &self.arms {
            if !arm.pattern.match_value(&value, context)? {
                continue;
            }
            if let Some(guard) = &arm.guard {
                let guard_value = pass_control_flow!(guard.execute(context)?);
                if !guard_value.load_value()? {
                    continue;
                }
            }
            return arm.body.execute(context);
        }
        Err(Error::new(
            ErrorId::NonExhaustivePatterns,
            &self.syn_repr,
            "non-exhaustive patterns",
            "value did not match any match arm",
            context.error_level,
        ))
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(
                self.base
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            arms: self
                .arms
                .iter()
                .map(|arm| arm.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }

    pub fn lift_temporaries(&mut self, context: &mut AnalysisContext<'_>) -> Vec<Local> {
        // Only the scrutinee is evaluated unconditionally; arm guards and arm bodies run
        // for at most one arm, so they keep their temporaries to themselves.
        self.base
            .extract_into_temporary(context)
            .into_iter()
            .collect()
    }
}
