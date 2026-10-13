use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scoped,
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct ReturnExpression {
    pub value: Option<Box<Expression>>,
    #[debug(skip)]
    pub span: Span,
}

impl ReturnExpression {
    pub fn new(
        span: &Span,
        value: Option<&scoped::Expr>,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            value: value
                .map(|expr| Expression::new(expr, context))
                .transpose()?
                .map(Box::new),
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        if let Some(value) = &mut self.value {
            results.add(value.resolve(context));
        }
        // Whatever is returned has to match the return type of the enclosing function.
        if let Some(fn_type) = context.type_.as_fn() {
            let return_type = fn_type.return_type().clone();
            results.add(self.check_value_against_return_type(context, &return_type));
        }
        results.add(context.equalize_types(self_type, &self.span, &Type::Never, None));
        results.into()
    }

    /// The expression a `return` hands back is a coercion site, like an argument or the
    /// tail expression of a block: `return p` where `p` is a `*mut T` reaches a `*const T`
    /// return type.
    fn check_value_against_return_type(
        &mut self,
        context: &mut AnalysisContext<'_>,
        return_type: &Type,
    ) -> Result<()> {
        let Some(value) = &mut self.value else {
            return context.equalize_types(&Type::UNIT, &self.span, return_type, None);
        };
        if context.coerce(value, return_type)? {
            return Ok(());
        }
        let (value_type, value_span) = (value.type_.clone(), value.span.clone());
        context.equalize_types(&value_type, &value_span, return_type, None)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            value: self
                .value
                .as_ref()
                .map(|value| value.substitute_params(context))
                .transpose()?
                .map(Box::new),
            span: self.span.clone(),
        })
    }
}
