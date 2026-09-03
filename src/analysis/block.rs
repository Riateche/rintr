use {
    crate::{
        analysis::{context::AnalysisContext, statement::Statement},
        error::{ErrorLevel, Result},
        scopes::Definitions,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::iter::once,
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Block {
    pub statements: Vec<Statement>,
    pub syn_repr: syn::Block,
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
            syn_repr,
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
                Statement::Drop(_) => {}
            }
        }
        if let Some((return_type, return_type_span)) = require_return_type {
            for (type_, span) in self.returned_types() {
                context.equalize_types(&type_, &span, return_type, Some(return_type_span))?;
            }
        }
        Ok(())
    }

    pub fn last_expr_type(&self) -> (Type, Span) {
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
        once(self.last_expr_type())
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        // Walking the whole statement tree would rebuild it unchanged.
        if mapping.is_empty() {
            return Ok(self.clone());
        }
        Ok(Self {
            statements: self
                .statements
                .iter()
                .map(|statement| statement.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
