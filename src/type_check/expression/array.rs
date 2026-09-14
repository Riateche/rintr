use {
    crate::{
        definitions::{ConstParameterValue, ParamMapping},
        error::{ErrorLevel, Result, ResultCollector},
        packages::Definitions,
        type_::{ArrayType, IntegerValue, Type},
        type_check::{context::AnalysisContext, expression::Expression},
    },
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArrayExpression {
    pub elements: Vec<Expression>,
    pub syn_repr: syn::ExprArray,
}

impl ArrayExpression {
    pub fn new(syn_repr: syn::ExprArray, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            elements: syn_repr
                .elems
                .iter()
                .map(|element| Expression::new(element.clone(), context))
                .collect::<Result<_>>()?,
            syn_repr,
        })
    }

    /// The length is the element count, which is known from the syntax alone.
    fn length(&self) -> ConstParameterValue {
        IntegerValue::USize(self.elements.len()).into()
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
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
                    &element.syn_repr.span(),
                    self_type.item(),
                    Some(&self.syn_repr.span()),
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
                    &element.syn_repr.span(),
                    &first.type_,
                    Some(&first.syn_repr.span()),
                ));
            }
            // The expression's own type goes first and the expected type second, so a
            // mismatch reports the annotation as expected and the literal as provided.
            let new_self_type = Type::from(ArrayType::new(first.type_.clone(), self.length()));
            results.add(context.equalize_types(
                &new_self_type,
                &self.syn_repr.span(),
                self_type,
                None,
            ));
        } else if !matches!(self_type, Type::Array(_)) {
            // `[]` has no element to take the item type from, so the only thing that can be
            // said is that the type is an array of length zero -- of what, the annotation
            // has to say. Without one, the final pass reports it as uninferable.
            let new_self_type = Type::from(ArrayType::new(Type::Infer, self.length()));
            results.add(context.equalize_types(
                &new_self_type,
                &self.syn_repr.span(),
                self_type,
                None,
            ));
        }
        results.into()
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            elements: self
                .elements
                .iter()
                .map(|element| element.substitute_params(context, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
