use {
    crate::{
        definitions::{ConstParameterValue, SubstitutionContext},
        error::{Result, ResultCollector},
        scoped,
        type_::{ArrayType, IntegerValue, Type},
        type_check::{context::AnalysisContext, expression::Expression},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct ArrayExpression {
    pub elements: Vec<Expression>,
    pub span: Span,
}

impl ArrayExpression {
    pub fn new(
        span: &Span,
        elements: &[scoped::Expr],
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            elements: elements
                .iter()
                .map(|element| Expression::new(element, context))
                .collect::<Result<_>>()?,
            span: span.clone(),
        })
    }

    /// The length is the element count, which is known from the syntax alone.
    fn length(&self) -> ConstParameterValue {
        IntegerValue::USize(self.elements.len()).into()
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        for element in &mut self.elements {
            results.add(element.resolve(context));
        }

        // Push an annotation down before building anything, so `let a: [u8; 2] = [1, 2]`
        // types its literals in the same pass rather than waiting for the array type to be
        // equalized and then propagated back.
        if let Type::Array(self_type) = self_type {
            for element in &self.elements {
                results.add(context.equalize_types(
                    &element.type_,
                    &element.span,
                    self_type.item(),
                    Some(&self.span),
                ));
            }
        }

        // Every element has the one item type, so they are equalized against the first one.
        // Doing it here rather than through the built array type is what points a mismatch
        // at the offending element instead of at the whole literal.
        if let Some((first, rest)) = self.elements.split_first() {
            for element in rest {
                results.add(context.equalize_types(
                    &element.type_,
                    &element.span,
                    &first.type_,
                    Some(&first.span),
                ));
            }
            // The expression's own type goes first and the expected type second, so a
            // mismatch reports the annotation as expected and the literal as provided.
            let new_self_type = Type::from(ArrayType::new(first.type_.clone(), self.length()));
            results.add(context.equalize_types(&new_self_type, &self.span, self_type, None));
        } else if !matches!(self_type, Type::Array(_)) {
            // `[]` has no element to take the item type from, so the only thing that can be
            // said is that the type is an array of length zero -- of what, the annotation
            // has to say. Without one, the final pass reports it as uninferable.
            let new_self_type = Type::from(ArrayType::new(Type::Infer, self.length()));
            results.add(context.equalize_types(&new_self_type, &self.span, self_type, None));
        }
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            elements: self
                .elements
                .iter()
                .map(|element| element.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            span: self.span.clone(),
        })
    }
}
