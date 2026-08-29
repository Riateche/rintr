use {
    crate::{
        analysis::{
            block::Block, context::AnalysisContext, expression::Expression, local::Local,
            pattern::Pattern,
        },
        bail,
        context::InterpreterContext,
        error::{ErrorLevel, Result, ResultCollector, unsupported},
        execution::{ExecutionContext, ExpressionOutput},
        scope_path::ScopePathComponent,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForLoopExpression {
    pub pattern: Pattern,
    pub iterator: Box<Expression>,
    pub body: Block,
    pub syn_repr: syn::ExprForLoop,
}

impl ForLoopExpression {
    pub fn new(syn_repr: syn::ExprForLoop, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let iterator = Box::new(Expression::new((*syn_repr.expr).clone(), context)?);
        let mut new_context = context.enter_scope(ScopePathComponent::for_loop(&syn_repr));
        let pattern = Pattern::new((*syn_repr.pat).clone(), &mut new_context)?;
        let body = Block::new(syn_repr.body.clone(), &mut new_context)?;
        Ok(Self {
            pattern,
            iterator,
            body,
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.iterator.resolve(context));
        let mut new_context = context.enter_scope(ScopePathComponent::block(&self.syn_repr.body));
        results.add(self.pattern.resolve(&mut new_context));
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        // TODO: forbid breaks with value inside for loop
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::UNIT, None));
        results.into()
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        // Needs `IntoIterator`, which is not resolved during analysis yet.
        bail!(unsupported(&self.syn_repr, "for loop", context.error_level));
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
            iterator: Box::new(self.iterator.substitute_params(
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

    pub fn lift_temporaries(&mut self, context: &mut AnalysisContext<'_>) -> Vec<Local> {
        // The iterator is evaluated once, before the loop starts. The body is a block, and
        // its temporaries have to live and die inside a single iteration.
        self.iterator
            .extract_into_temporary(context)
            .into_iter()
            .collect()
    }
}
