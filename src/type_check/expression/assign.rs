use {
    crate::{
        definitions::ParamMapping,
        error::{ErrorLevel, Result, ResultCollector},
        packages::Definitions,
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::borrow::Cow,
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynExprAssign {
    ExprAssign(syn::ExprAssign),
    Generated(syn::Expr),
}

impl SynExprAssign {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynExprAssign::ExprAssign(expr) => expr.span(),
            SynExprAssign::Generated(expr) => expr.span(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssignExpression {
    pub left: Box<Expression>,
    pub right: Box<Expression>,
    pub syn_repr: SynExprAssign,
}

impl AssignExpression {
    pub fn new(syn_repr: syn::ExprAssign, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut left = Expression::new((*syn_repr.left).clone(), context)?;
        // Assigning to it is what makes it a mutable place.
        left.mark_mutable_place();
        Ok(Self {
            left: Box::new(left),
            right: Box::new(Expression::new((*syn_repr.right).clone(), context)?),
            syn_repr: syn_repr.into(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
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
        context: Definitions<'_>,
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            left: Box::new(self.left.substitute_params(context, mapping, error_level)?),
            right: Box::new(
                self.right
                    .substitute_params(context, mapping, error_level)?,
            ),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
