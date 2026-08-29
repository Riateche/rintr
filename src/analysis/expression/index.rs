use {
    crate::{
        analysis::{context::AnalysisContext, expression::Expression, local::Local},
        context::InterpreterContext,
        error::{Context, ErrorLevel, Result, ResultCollector, unsupported},
        execution::{ExecutionContext, ExpressionOutput},
        operators::WELL_KNOWN_TRAITS,
        scopes::TraitRequest,
        type_::Type,
    },
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

// Temporary representation, should be promoted to `CallExpression`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexExpression {
    pub base: Box<Expression>,
    pub index: Box<Expression>,
    pub syn_repr: syn::ExprIndex,
}

impl IndexExpression {
    pub fn new(syn_repr: syn::ExprIndex, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            index: Box::new(Expression::new((*syn_repr.index).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, _self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.base.resolve(context));
        results.add(self.index.resolve(context));
        let trait_path = &WELL_KNOWN_TRAITS.index;
        let impls = results.add_value(context.interpreter.scopes.trait_impls(
            context.interpreter,
            &self.base.type_,
            TraitRequest::Path(trait_path),
            &self.syn_repr.span(),
            context.error_level,
        ));
        let impls = impls
            .into_iter()
            .flatten()
            .filter(|impl_| {
                if self
                    .index
                    .type_
                    .as_numeric()
                    .is_some_and(|n| n.is_unknown_integer())
                {
                    impl_
                        .trait_instance()
                        .arguments()
                        .first()
                        .is_some_and(|arg| {
                            arg.as_numeric().is_some_and(|arg| arg.is_known_integer())
                        })
                } else {
                    true
                }
            })
            .collect_vec();
        if impls.len() == 1 {
            let arg_type = results.add_value(
                impls[0]
                    .trait_instance()
                    .arguments()
                    .first()
                    .context(context.error_level, "missing generic arg in index trait"),
            );
            if let Some(arg_type) = arg_type {
                results.add(
                    context.equalize_types(
                        &self.index.type_,
                        &self.index.syn_repr.span(),
                        arg_type,
                        impls[0]
                            .syn_item()
                            .trait_
                            .as_ref()
                            .and_then(|t| t.1.segments.last())
                            .map(|s| s.span())
                            .as_deref(),
                    ),
                );
            }
        }
        results.into()
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        // `Index` is never promoted to a call, so there is nothing to execute.
        crate::bail!(unsupported(
            &self.syn_repr,
            "index expression",
            context.error_level
        ));
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(
                self.base
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            index: Box::new(
                self.index
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            syn_repr: self.syn_repr.clone(),
        })
    }

    pub fn lift_temporaries(&mut self, context: &mut AnalysisContext<'_>) -> Vec<Local> {
        let mut temporaries = Vec::new();
        // A base that is already a place is left alone by `extract_into_temporary`.
        if let Some(local) = self.base.extract_into_temporary(context) {
            temporaries.push(local);
        }
        if let Some(local) = self.index.extract_into_temporary(context) {
            temporaries.push(local);
        }
        temporaries
    }
}
