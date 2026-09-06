use {
    crate::{
        error::{ErrorLevel, Result, ResultCollector},
        packages::Definitions,
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArrayExpression {
    pub elements: Vec<Expression>,
    syn_repr: syn::ExprArray,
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

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        for item in &mut self.elements {
            results.add(item.resolve(context));
            results.add(context.equalize_types(
                &item.type_,
                &item.syn_repr.span(),
                self_type,
                Some(&self.syn_repr.span()),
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
            elements: self
                .elements
                .iter()
                .map(|element| element.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
