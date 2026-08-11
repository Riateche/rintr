use {
    crate::{
        analysis::{expression::Expression, function::FunctionAnalysisContext},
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
pub struct AssignExpression {
    pub left: Box<Expression>,
    pub right: Box<Expression>,
    pub syn_repr: syn::ExprAssign,
}

impl AssignExpression {
    pub fn new(
        syn_repr: syn::ExprAssign,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            left: Box::new(Expression::new((*syn_repr.left).clone(), context)?),
            right: Box::new(Expression::new((*syn_repr.right).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.left.resolve(context));
        results.add(self.right.resolve(context));
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::UNIT, None));
        results.add(context.equalize_types(
            &self.left.type_,
            &self.left.syn_repr.span(),
            &self.right.type_,
            Some(&self.right.syn_repr.span()),
        ));
        // TODO: verify that left is a valid place expression.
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
            left: Box::new(
                self.left
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            right: Box::new(
                self.right
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
