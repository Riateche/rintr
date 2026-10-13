use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scope_path::ScopePath,
        scoped,
        type_::Type,
        type_check::{
            block::Block,
            context::{AnalysisContext, BreakTarget},
            expression::Expression,
            pattern::Pattern,
        },
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct ForLoopExpression {
    pub pattern: Pattern,
    pub iterator: Box<Expression>,
    pub body: Block,
    /// The scope holding the pattern and the body, as assigned by scope initialization.
    ///
    /// The iterable is not in it: it is evaluated before the pattern binds anything.
    pub scope: ScopePath,
    pub label: Option<syn::Label>,
    pub span: Span,
}

impl ForLoopExpression {
    pub fn new(
        span: &Span,
        label: Option<&syn::Label>,
        pat: &syn::Pat,
        scope: &ScopePath,
        iterator: &scoped::Expr,
        body: &scoped::Block,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let iterator = Box::new(Expression::new(iterator, context)?);
        let mut new_context = context.enter_scope(scope);
        let pattern = Pattern::new(pat.clone(), &mut new_context)?;
        let body = Block::new(body, &mut new_context)?;
        Ok(Self {
            pattern,
            iterator,
            body,
            scope: scope.clone(),
            label: label.cloned(),
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        results.add(self.iterator.resolve(context));
        // A `for` loop always produces `()`, so a `break` leaving it has no value to check
        // against it.
        let mut new_context = context.enter_break_target(
            &self.scope,
            BreakTarget::unit_loop(self.label.clone().map(Into::into)),
        );
        results.add(self.pattern.resolve(&mut new_context));
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        results.add(context.equalize_types(self_type, &self.span, &Type::UNIT, None));
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            pattern: self.pattern.substitute_params(context)?,
            iterator: Box::new(self.iterator.substitute_params(context)?),
            body: self.body.substitute_params(context)?,
            scope: self.scope.clone(),
            label: self.label.clone(),
            span: self.span.clone(),
        })
    }
}
