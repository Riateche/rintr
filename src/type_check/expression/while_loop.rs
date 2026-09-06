use {
    crate::{
        error::{ErrorLevel, Result, ResultCollector},
        packages::Definitions,
        scope_path::ScopePathComponent,
        type_::Type,
        type_check::{block::Block, context::AnalysisContext, expression::Expression},
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhileLoopExpression {
    pub condition: Box<Expression>,
    pub body: Block,
    pub syn_repr: syn::ExprWhile,
}

impl WhileLoopExpression {
    pub fn new(syn_repr: syn::ExprWhile, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut new_context = context.enter_scope(ScopePathComponent::while_(&syn_repr));
        let condition = Box::new(Expression::new((*syn_repr.cond).clone(), &mut new_context)?);
        let body = Block::new(syn_repr.body.clone(), &mut new_context)?;
        Ok(Self {
            condition,
            body,
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let mut new_context = context.enter_scope(ScopePathComponent::while_(&self.syn_repr));
        results.add(self.condition.resolve(&mut new_context));
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        results.add(context.equalize_types(
            &self.condition.type_,
            &self.condition.syn_repr.span(),
            &Type::BOOL,
            None,
        ));
        let (last_expr_type, last_expr_span) = self.body.last_expr_type();
        results.add(context.equalize_types(&last_expr_type, &last_expr_span, &Type::UNIT, None));
        // A `while` loop always produces a unit value.
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::UNIT, None));
        // TODO: forbid breaks with value inside while loop
        results.into()
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            condition: Box::new(self.condition.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?),
            body: self
                .body
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
