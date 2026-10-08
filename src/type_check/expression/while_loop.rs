use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scope_path::ScopePathComponent,
        type_::Type,
        type_check::{
            block::Block,
            context::{AnalysisContext, BreakTarget},
            expression::Expression,
        },
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct WhileLoopExpression {
    pub condition: Box<Expression>,
    pub body: Block,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::ExprWhile>,
}

impl WhileLoopExpression {
    pub fn new(syn_repr: syn::ExprWhile, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut new_context = context.enter_scope(ScopePathComponent::while_(&syn_repr));
        let condition = Box::new(Expression::new((*syn_repr.cond).clone(), &mut new_context)?);
        let body = Block::new(syn_repr.body.clone(), &mut new_context)?;
        Ok(Self {
            condition,
            body,
            syn_repr: Arc::new(syn_repr),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        // A `while` loop always produces `()`, so a `break` leaving it has no value to
        // check against it.
        let mut new_context = context.enter_break_target(
            ScopePathComponent::while_(&self.syn_repr),
            BreakTarget::unit_loop(self.syn_repr.label.clone().map(Into::into)),
        );
        results.add(self.condition.resolve(&mut new_context));
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        results.add(context.equalize_types(
            &self.condition.type_,
            &self.condition.syn_repr.span(),
            &Type::BOOL,
            None,
        ));
        let (last_expr_type, last_expr_span) = self.body.returned_expr_type();
        results.add(context.equalize_types(&last_expr_type, &last_expr_span, &Type::UNIT, None));
        // A `while` loop always produces a unit value.
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::UNIT, None));
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            condition: Box::new(self.condition.substitute_params(context)?),
            body: self.body.substitute_params(context)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
