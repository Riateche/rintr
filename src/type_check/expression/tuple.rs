use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        scoped,
        type_::{TupleType, Type},
        type_check::{context::AnalysisContext, expression::Expression},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct TupleExpression {
    pub fields: Vec<Expression>,
    pub span: Span,
}

impl TupleExpression {
    pub fn new(
        span: &Span,
        fields: &[scoped::Expr],
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            fields: fields
                .iter()
                .map(|element| Expression::new(element, context))
                .collect::<Result<_>>()?,
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        for field in &mut self.fields {
            results.add(field.resolve(context));
        }
        if let Type::Tuple(self_type) = self_type
            && self_type.fields().len() == self.fields.len()
        {
            for (item, self_type_item) in self.fields.iter().zip(self_type.fields()) {
                results.add(context.equalize_types(
                    &item.type_,
                    &item.span,
                    self_type_item,
                    Some(&self.span),
                ));
            }
        } else {
            let new_self_type = Type::Tuple(TupleType::new(
                self.fields.iter().map(|e| e.type_.clone()).collect(),
            ));
            // The expression's own type goes first and the expected type second, so a
            // mismatch reports the annotation as expected and the literal as provided.
            results.add(context.equalize_types(&new_self_type, &self.span, self_type, None));
        }
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            fields: self
                .fields
                .iter()
                .map(|field| field.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            span: self.span.clone(),
        })
    }
}
