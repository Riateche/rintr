use {
    crate::{
        Error, ErrorId, bail,
        definitions::SubstitutionContext,
        error::{ErrorLevel, Result, ResultCollector},
        scope_path::ScopePathComponent,
        type_::Type,
        type_check::{
            block::Block, context::AnalysisContext, expression::Expression, pattern::Pattern,
        },
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

/// `if let PAT = SCRUTINEE { .. } else { .. }`.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct IfLetExpression {
    pub scrutinee: Box<Expression>,
    pub pattern: Pattern,
    pub then: Block,
    pub else_: Option<Box<Expression>>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::ExprIf>,
}

impl IfLetExpression {
    /// Build the expression for an `if` whose condition is a `let`.
    ///
    /// The caller decides which of the two `if` kinds this is, by looking at the condition.
    pub fn new(syn_repr: syn::ExprIf, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let syn::Expr::Let(let_) = &*syn_repr.cond else {
            bail!(Error::new(
                ErrorId::Internal,
                &syn_repr.cond,
                "`if let` expression without a `let` condition",
                "not a `let`",
                context.error_level,
            ));
        };
        let let_ = let_.clone();
        // The pattern's bindings are in scope for the condition and the then branch, which
        // is what this scope is; the `else` branch is a block scope of its own.
        let mut new_context = context.enter_scope(ScopePathComponent::if_then(&syn_repr));
        let scrutinee = Box::new(Expression::new((*let_.expr).clone(), &mut new_context)?);
        let pattern = Pattern::new((*let_.pat).clone(), &mut new_context)?;
        let then = Block::new(syn_repr.then_branch.clone(), &mut new_context)?;
        drop(new_context);
        Ok(Self {
            scrutinee,
            pattern,
            then,
            else_: syn_repr
                .else_branch
                .as_ref()
                .map(|(_, expr)| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            syn_repr: Arc::new(syn_repr),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let mut new_context = context.enter_scope(ScopePathComponent::if_then(&self.syn_repr));
        results.add(self.scrutinee.resolve(&mut new_context));
        results.add(self.pattern.resolve(&mut new_context));
        results.add(self.then.resolve(&mut new_context, None));
        drop(new_context);
        // The pattern matches the value, so it has the value's type.
        results.add(context.equalize_types(
            &self.pattern.type_,
            &self.pattern.syn_repr.span(),
            &self.scrutinee.type_,
            Some(&self.scrutinee.syn_repr.span()),
        ));
        if let Some(else_) = &mut self.else_ {
            results.add(else_.resolve(context));
        }

        let (then_type, then_span) = self.then.returned_expr_type();
        if let Some(else_) = &self.else_ {
            results.add(context.equalize_types(
                &then_type,
                &then_span,
                self_type,
                Some(&self.syn_repr.span()),
            ));
            results.add(context.equalize_types(
                &then_type,
                &then_span,
                &else_.type_,
                Some(&else_.syn_repr.span()),
            ));
        } else {
            // Without an `else` there is nothing to produce when the pattern doesn't match,
            // so both the branch and the expression are unit.
            results.add(context.equalize_types(&then_type, &then_span, &Type::UNIT, None));
            results.add(context.equalize_types(
                self_type,
                &self.syn_repr.span(),
                &Type::UNIT,
                None,
            ));
        }
        results.into()
    }

    /// The type both branches produce, for the temporary an `Anywhere` destination needs.
    pub fn type_of_branches(&self) -> Type {
        self.else_
            .as_ref()
            .map_or(Type::UNIT, |else_| else_.type_.clone())
    }

    /// The `else` branch, checked to be something that can be lowered as one.
    pub fn else_branch(&self) -> Result<Option<&Expression>> {
        let Some(else_) = &self.else_ else {
            return Ok(None);
        };
        if !else_.kind.is_block() && !else_.kind.is_if() {
            bail!(
                ErrorLevel::Detailed,
                "else is not block or if: {:?}",
                else_.syn_repr
            );
        }
        Ok(Some(else_))
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            scrutinee: Box::new(self.scrutinee.substitute_params(context)?),
            pattern: self.pattern.substitute_params(context)?,
            then: self.then.substitute_params(context)?,
            else_: self
                .else_
                .as_ref()
                .map(|else_| else_.substitute_params(context))
                .transpose()?
                .map(Box::new),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
