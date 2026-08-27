use {
    crate::{
        analysis::{context::AnalysisContext, expression::Expression},
        context::InterpreterContext,
        error::{ErrorLevel, Result, ResultCollector},
        execution::{ExecutionContext, ExpressionOutput, ExpressionOutput2},
        pass_control_flow, pass_control_flow2,
        type_::Type,
        value::{RefMutValue, RefValue, ValueBox},
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::borrow::Cow,
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReferenceExpression {
    // from syn_repr: mutability
    pub base: Box<Expression>,
    pub syn_repr: SynReference,
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynReference {
    Reference(syn::ExprReference),
    MethodReceiver {
        receiver_expression: syn::Expr,
        is_mutable: bool,
    },
}

impl SynReference {
    pub fn is_mutable(&self) -> bool {
        match self {
            SynReference::Reference(expr) => expr.mutability.is_some(),
            SynReference::MethodReceiver { is_mutable, .. } => *is_mutable,
        }
    }

    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynReference::Reference(expr) => expr.span(),
            SynReference::MethodReceiver {
                receiver_expression,
                ..
            } => receiver_expression.span(),
        }
    }
}

impl ReferenceExpression {
    pub fn new(syn_repr: syn::ExprReference, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            syn_repr: syn_repr.into(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.base.resolve(context));
        let target = Box::new(self.base.type_.clone());
        let type_ = if self.syn_repr.is_mutable() {
            Type::RefMut { target }
        } else {
            Type::Ref { target }
        };
        results.add(context.equalize_types(&type_, &self.syn_repr.span(), self_type, None));
        results.into()
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let target = pass_control_flow!(self.base.execute(context)?);
        // Borrow errors point at what is being borrowed.
        let span = self.base.syn_repr.span();
        let value = if self.syn_repr.is_mutable() {
            ValueBox::new(RefMutValue::new(&span, &target)?)
        } else {
            ValueBox::new(RefValue::new(&span, &target)?)
        };
        // Referring to a temporary keeps it alive for the rest of the statement.
        context.frame.extend_lifetime_until_end_of_statement(target);
        Ok(ExpressionOutput::Value(value))
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        let target = pass_control_flow2!(self.base.execute2(context)?);
        let ref_memory = context
            .self_stack_memory()?
            .store_and_clone(&target.addr())?;
        Ok(ExpressionOutput2::Value(ref_memory))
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
            syn_repr: self.syn_repr.clone(),
        })
    }
}
