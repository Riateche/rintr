use {
    crate::{
        analysis::{context::AnalysisContext, expression::Expression, local::Local},
        context::InterpreterContext,
        error::{ErrorLevel, Result, ResultCollector},
        execution::{ExecutionContext, ExpressionOutput},
        pass_control_flow,
        type_::{TupleType, Type},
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
            results.add(context.equalize_types(
                self_type,
                &self.syn_repr.span(),
                &new_self_type,
                None,
            ));
        }
        results.into()
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let mut fields = Vec::with_capacity(self.fields.len());
        for field in &self.fields {
            fields.push(pass_control_flow!(field.execute(context)?));
        }
        let output = context.self_stack_memory()?;
        output.set_from_multiple(&fields)?;
        Ok(ExpressionOutput::Value(output))
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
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

    pub fn lift_temporaries(&mut self, context: &mut AnalysisContext<'_>) -> Vec<Local> {
        let mut temporaries = Vec::new();
        for field in &mut self.fields {
            if let Some(local) = field.extract_into_temporary(context) {
                temporaries.push(local);
            }
        }
        temporaries
    }
}
