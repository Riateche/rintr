use {
    crate::{
        analysis::{block::Block, context::AnalysisContext, expression::Expression, local::Local},
        context::InterpreterContext,
        error::{ErrorLevel, Result, ResultCollector},
        execution::{ExecutionContext, ExpressionOutput},
        pass_control_flow,
        scope_path::ScopePathComponent,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IfExpression {
    pub condition: Box<Expression>,
    pub then: Block,
    pub else_: Option<Box<Expression>>,
    pub syn_repr: syn::ExprIf,
}

impl IfExpression {
    pub fn new(syn_repr: syn::ExprIf, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut new_context = context.enter_scope(ScopePathComponent::if_then(&syn_repr));
        let condition = Box::new(Expression::new((*syn_repr.cond).clone(), &mut new_context)?);
        let then = Block::new(syn_repr.then_branch.clone(), &mut new_context)?;
        drop(new_context);
        Ok(Self {
            condition,
            then,
            else_: syn_repr
                .else_branch
                .as_ref()
                .map(|(_, expr)| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let mut new_context = context.enter_scope(ScopePathComponent::if_then(&self.syn_repr));
        results.add(self.condition.resolve(&mut new_context));
        results.add(self.then.resolve(&mut new_context, None));
        drop(new_context);
        if let Some(else_) = &mut self.else_ {
            results.add(else_.resolve(context));
        }
        if context.strength >= 1 {
            results.add(context.equalize_types(
                &self.condition.type_,
                &self.condition.syn_repr.span(),
                &Type::BOOL,
                None,
            ));
        }
        let (then_last_expr_type, then_last_expr_span) = self.then.last_expr_type();

        if let Some(else_) = &self.else_ {
            results.add(context.equalize_types(
                &then_last_expr_type,
                &then_last_expr_span,
                self_type,
                Some(&self.syn_repr.span()),
            ));
            results.add(context.equalize_types(
                &then_last_expr_type,
                &then_last_expr_span,
                &else_.type_,
                Some(&else_.syn_repr.span()),
            ));
        } else {
            results.add(context.equalize_types(
                &then_last_expr_type,
                &then_last_expr_span,
                &Type::UNIT,
                None,
            ));
            // Without an else branch the expression itself is a unit value, whatever
            // the branch does.
            results.add(context.equalize_types(
                self_type,
                &self.syn_repr.span(),
                &Type::UNIT,
                None,
            ));
        }
        results.into()
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let condition = pass_control_flow!(self.condition.execute(context)?);
        if condition.load_value()? {
            let output_memory = context.self_stack_memory()?;
            self.then.execute(context, &output_memory)
        } else if let Some(else_) = &self.else_ {
            else_.execute(context)
        } else {
            Ok(ExpressionOutput::unit())
        }
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            condition: Box::new(self.condition.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?),
            then: self
                .then
                .substitute_params(context, span, mapping, error_level)?,
            else_: self
                .else_
                .as_ref()
                .map(|else_| else_.substitute_params(context, span, mapping, error_level))
                .transpose()?
                .map(Box::new),
            syn_repr: self.syn_repr.clone(),
        })
    }

    pub fn lift_temporaries(&mut self, context: &mut AnalysisContext<'_>) -> Vec<Local> {
        // `then` is a block, and `else_` only runs when the condition is false; neither can
        // be hoisted to a point where it would always be evaluated.
        self.condition
            .extract_into_temporary(context)
            .into_iter()
            .collect()
    }
}
