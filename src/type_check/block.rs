use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        type_::Type,
        type_check::{
            context::AnalysisContext,
            expression::{Expression, coerce_deref, coerce_pointer},
            statement::Statement,
        },
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::iter::once,
    std::sync::Arc,
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct Block {
    pub statements: Vec<Statement>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::Block>,
}

impl Block {
    pub fn new(syn_repr: syn::Block, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut statements = Vec::new();
        for statement in &syn_repr.stmts {
            if let Some(statement) = Statement::new(statement.clone(), context)? {
                statements.push(statement);
            }
        }
        Ok(Self {
            statements,
            syn_repr: Arc::new(syn_repr),
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut AnalysisContext<'_>,
        require_return_type: Option<(&Type, &Span)>,
    ) -> Result<()> {
        for statement in &mut self.statements {
            match statement {
                Statement::Local(local) => {
                    local.resolve(context)?;
                }
                Statement::Expr(expression, _semi) => {
                    expression.resolve(context)?;
                }
            }
        }
        if let Some((return_type, return_type_span)) = require_return_type
            && !self.coerce_returned_expr(context, return_type)?
        {
            for (type_, span) in self.returned_types() {
                context.equalize_types(&type_, &span, return_type, Some(return_type_span))?;
            }
        }
        Ok(())
    }

    /// The expression whose value the block produces, if it has one.
    ///
    /// `None` for a block that produces `()` -- one ending in a statement rather than in an
    /// expression -- and for one made unreachable by a diverging statement, which
    /// [`Self::returned_expr_type`] reports as `Never` rather than as its tail's own type.
    fn returned_expr_mut(&mut self) -> Option<&mut Expression> {
        if self
            .statements
            .iter()
            .filter_map(|s| s.as_expr())
            .any(|(expr, _semi)| expr.type_().is_never())
        {
            return None;
        }
        self.statements
            .iter_mut()
            .rev()
            .filter_map(|s| s.as_expr_mut())
            .find_map(|(expr, semi)| semi.is_none().then_some(expr))
    }

    /// Coerce the value the block produces to the type the block is required to have.
    ///
    /// A tail expression is a coercion site, like an argument or the initializer of an
    /// ascribed `let`. For example, `fn f() -> *const T { g() }` where `g` returns `*mut T`
    /// is accepted.
    ///
    /// Returns `true` when the caller must leave the two types alone for this round:
    /// equalizing a tail that is still being inferred would pin it to the return type, and
    /// the coercion a later round would have made then has no way back.
    fn coerce_returned_expr(
        &mut self,
        context: &mut AnalysisContext<'_>,
        return_type: &Type,
    ) -> Result<bool> {
        let Some(expr) = self.returned_expr_mut() else {
            return Ok(false);
        };
        if let Some(coerced) =
            coerce_deref(context, expr, return_type)?.or(coerce_pointer(expr, return_type)?)
        {
            *expr = coerced;
            *context.had_progress = true;
            return Ok(false);
        }
        Ok(context.strength == 0
            && !context.ensure_full_resolution
            && (return_type.is_ref() || return_type.is_pointer())
            && expr.type_.has_inference_variables())
    }

    pub fn returned_expr_type(&self) -> (Type, Span) {
        // A statement that diverges makes the rest of the block unreachable, so the
        // block produces no value of its own — `fn f() -> u32 { return 1; }` is not a
        // block of type `()`.
        if let Some((expr, _semi)) = self
            .statements
            .iter()
            .filter_map(|s| s.as_expr())
            .find(|(expr, _semi)| expr.type_().is_never())
        {
            return (Type::Never, expr.syn_repr.span().into_owned());
        }
        self.statements
            .iter()
            .rev()
            .find_map(|s| s.as_expr())
            .filter(|(_expr, semi)| semi.is_none())
            .map(|(expr, _semi)| (expr.type_().clone(), expr.syn_repr.span().into_owned()))
            .unwrap_or_else(|| (Type::UNIT, self.syn_repr.brace_token.span.close()))
    }

    pub fn returned_types(&self) -> impl Iterator<Item = (Type, Span)> {
        // TODO: add output type of any matching break/return expression inside the block.
        once(self.returned_expr_type())
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        // Walking the whole statement tree would rebuild it unchanged.
        if context.mapping.is_empty() {
            return Ok(self.clone());
        }
        Ok(Self {
            statements: self
                .statements
                .iter()
                .map(|statement| statement.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
