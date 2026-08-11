use {
    crate::{
        analysis::{expression::Expression, function::FunctionAnalysisContext, pattern::Pattern},
        error::{Result, ResultCollector},
        scope_path::ScopePathComponent,
        type_::Type,
    },
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Box<Expression>>,
    pub body: Box<Expression>,
    pub syn_repr: syn::Arm,
}

impl MatchArm {
    pub fn new(syn_repr: syn::Arm, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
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

    pub fn resolve(&mut self, context: &mut FunctionAnalysisContext<'_>) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let mut new_context = context.enter_scope(ScopePathComponent::match_arm(&self.syn_repr));
        results.add(self.pattern.resolve(&mut new_context));
        if let Some(guard) = &mut self.guard {
            results.add(guard.resolve(&mut new_context));
        }
        results.add(self.body.resolve(&mut new_context));
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct MatchExpression {
    pub base: Box<Expression>,
    pub arms: Vec<MatchArm>,
    pub syn_repr: syn::ExprMatch,
}

impl MatchExpression {
    pub fn new(
        syn_repr: syn::ExprMatch,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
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

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.base.resolve(context));
        for arm in &mut self.arms {
            results.add(arm.resolve(context));
            results.add(context.equalize_types(
                &arm.body.type_,
                &arm.body.syn_repr.span(),
                self_type,
                Some(&self.syn_repr.span()),
            ));
        }
        results.into()
    }
}
