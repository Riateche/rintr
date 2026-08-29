use {
    crate::{
        analysis::{context::AnalysisContext, expression::Expression, local::Local},
        context::InterpreterContext,
        error::{ErrorLevel, Result, ResultCollector},
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParenthesizedExpression {
    pub inner: Box<Expression>,
    pub syn_repr: syn::ExprParen,
}

impl ParenthesizedExpression {
    pub fn new(syn_repr: syn::ExprParen, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            inner: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.inner.resolve(context));
        results.add(context.equalize_types(
            self_type,
            &self.syn_repr.span(),
            &self.inner.type_,
            None,
        ));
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
            inner: Box::new(
                self.inner
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            syn_repr: self.syn_repr.clone(),
        })
    }

    pub fn lift_temporaries(&mut self, context: &mut AnalysisContext<'_>) -> Vec<Local> {
        self.inner
            .extract_into_temporary(context)
            .into_iter()
            .collect()
    }
}
