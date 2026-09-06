use {
    crate::{
        error::{ErrorLevel, Result, ResultCollector},
        packages::Definitions,
        type_::{TupleType, Type},
        type_check::{context::AnalysisContext, expression::Expression},
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TupleExpression {
    pub fields: Vec<Expression>,
    pub syn_repr: syn::ExprTuple,
}

impl TupleExpression {
    pub fn new(syn_repr: syn::ExprTuple, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            fields: syn_repr
                .elems
                .iter()
                .map(|element| Expression::new(element.clone(), context))
                .collect::<Result<_>>()?,
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        for field in &mut self.fields {
            results.add(field.resolve(context));
        }
        if let Type::Tuple(self_type) = self_type
            && self_type.fields().len() == self.fields.len()
        {
            for (item, self_type_item) in self.fields.iter().zip(self_type.fields()) {
                results.add(context.equalize_types(
                    &item.type_,
                    &item.syn_repr.span(),
                    self_type_item,
                    Some(&self.syn_repr.span()),
                ));
            }
        } else {
            let new_self_type = Type::Tuple(TupleType::new(
                self.fields.iter().map(|e| e.type_.clone()).collect(),
            ));
            // The expression's own type goes first and the expected type second, so a
            // mismatch reports the annotation as expected and the literal as provided.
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
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            fields: self
                .fields
                .iter()
                .map(|field| field.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
