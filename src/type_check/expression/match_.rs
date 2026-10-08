use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scope_path::ScopePathComponent,
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression, pattern::Pattern},
    },
    derive_more::From,
    proc_macro2::Span,
    quote::ToTokens,
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, sync::Arc},
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynArm {
    Arm(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::Arm>,
    ),
    Try {
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        expr: Arc<syn::ExprTry>,
        branch_index: usize,
    },
}

impl ToTokens for SynArm {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        match self {
            SynArm::Arm(arm) => arm.to_tokens(tokens),
            SynArm::Try { expr, .. } => expr.to_tokens(tokens),
        }
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Box<Expression>>,
    pub body: Box<Expression>,
    #[debug(skip)]
    pub syn_repr: SynArm,
}

impl MatchArm {
    pub fn new(syn_repr: syn::Arm, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let final_syn_repr = Arc::new(syn_repr.clone()).into();
        let mut new_context = context.enter_scope(ScopePathComponent::match_arm(&final_syn_repr));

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
            syn_repr: final_syn_repr,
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

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            pattern: self.pattern.substitute_params(context)?,
            guard: self
                .guard
                .as_ref()
                .map(|guard| guard.substitute_params(context))
                .transpose()?
                .map(Box::new),
            body: Box::new(self.body.substitute_params(context)?),
            syn_repr: self.syn_repr.clone(),
        })
    }
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynExprMatch {
    Match(#[serde(with = "serde_rc")] Arc<syn::ExprMatch>),
    Try(#[serde(with = "serde_rc")] Arc<syn::ExprTry>),
}

impl SynExprMatch {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynExprMatch::Match(expr) => expr.span(),
            SynExprMatch::Try(expr) => expr.span(),
        }
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct MatchExpression {
    pub base: Box<Expression>,
    pub arms: Vec<MatchArm>,
    #[debug(skip)]
    pub syn_repr: SynExprMatch,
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
            syn_repr: Arc::new(syn_repr).into(),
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
        }
        let every_arm_diverges = self.arms.iter().all(|arm| arm.body.type_.is_never());
        for arm in &self.arms {
            // Do not assign `!` type to the match if the branch has `!` type.
            // Otherwise, `!` would propagate to other non-diverging branches, which is incorrect.
            if every_arm_diverges || !arm.body.type_.is_never() {
                results.add(context.equalize_types(
                    &arm.body.type_,
                    &arm.body.syn_repr.span(),
                    self_type,
                    Some(&self.syn_repr.span()),
                ));
            }
        }
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context)?),
            arms: self
                .arms
                .iter()
                .map(|arm| arm.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
