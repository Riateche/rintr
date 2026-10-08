use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scope_path::ScopePathComponent,
        type_::Type,
        type_check::{
            block::Block,
            context::{AnalysisContext, BreakTarget},
        },
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct LoopExpression {
    pub body: Block,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::ExprLoop>,
}

impl LoopExpression {
    pub fn new(syn_repr: syn::ExprLoop, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut new_context = context.enter_scope(ScopePathComponent::block(&syn_repr.body));
        let body = Block::new(syn_repr.body.clone(), &mut new_context)?;
        Ok(Self {
            body,
            syn_repr: Arc::new(syn_repr),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        // `break x` is the only way a `loop` produces a value.
        // Every `break` inside checks itself against the target pushed here.
        let mut new_context = context.enter_break_target(
            ScopePathComponent::block(&self.syn_repr.body),
            BreakTarget::loop_(
                self.syn_repr.label.clone().map(Into::into),
                self_type.clone(),
            ),
        );
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        let (last_expr_type, last_expr_span) = self.body.returned_expr_type();
        results.add(context.equalize_types(&last_expr_type, &last_expr_span, &Type::UNIT, None));
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            body: self.body.substitute_params(context)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
