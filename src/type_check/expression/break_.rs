use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector},
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression, label::Label},
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct BreakExpression {
    pub value: Option<Box<Expression>>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::ExprBreak>,
}

impl BreakExpression {
    pub fn new(syn_repr: syn::ExprBreak, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            value: syn_repr
                .expr
                .as_ref()
                .map(|expr| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            syn_repr: Arc::new(syn_repr),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        if let Some(value) = &mut self.value {
            results.add(value.resolve(context));
        }
        results.add(self.check_value_against_target(context));
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::Never, None));
        results.into()
    }

    /// A `break` hands its value to the `loop` or labeled block it leaves, so the two have
    /// to agree. That construct's own `resolve` cannot check this: it only ever sees its
    /// body's tail expression, and `break` is the other way it produces a value.
    ///
    /// The value is also coerced, the way the expression a block or a `return` hands back
    /// is.
    fn check_value_against_target(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
        let label = self.syn_repr.label.clone().map(Label::from);
        // A `break` that targets nothing at all is reported during lowering, where jump
        // destinations are worked out; there is nothing to check it against here.
        let Some(target) = context.break_target(label.as_ref()) else {
            return Ok(());
        };
        // A `while` or `for` loop has nothing to hand a value to. Carrying one anyway is
        // rejected during lowering, where the destination a `break` writes to is worked
        // out -- checking it here as well would only replace that message with a worse one.
        let Some(break_type) = target.break_type.clone() else {
            return Ok(());
        };
        let Some(value) = &mut self.value else {
            return context.equalize_types(&Type::UNIT, &self.syn_repr.span(), &break_type, None);
        };
        if context.coerce(value, &break_type)? {
            return Ok(());
        }
        let (value_type, value_span) = (value.type_.clone(), value.syn_repr.span().into_owned());
        context.equalize_types(&value_type, &value_span, &break_type, None)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            value: self
                .value
                .as_ref()
                .map(|value| value.substitute_params(context))
                .transpose()?
                .map(Box::new),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
