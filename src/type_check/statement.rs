use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        scoped,
        type_check::{context::AnalysisContext, expression::Expression, local::Local},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::Token,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Statement {
    Local(Box<Local>),
    Expr(Box<Expression>, Option<Token![;]>),
}

impl Statement {
    pub fn new(node: &scoped::Stmt, context: &mut AnalysisContext<'_>) -> Result<Statement> {
        match node {
            scoped::Stmt::Local(local) => Ok(Self::Local(Box::new(Local::new(local, context)?))),
            scoped::Stmt::Expr { expr, semi_token } => Ok(Self::Expr(
                Box::new(Expression::new(expr, context)?),
                semi_token.clone(),
            )),
        }
    }

    /// Returns `true` if the statement is [`Expr`].
    ///
    /// [`Expr`]: Statement::Expr
    #[must_use]
    #[allow(dead_code)]
    pub fn is_expr(&self) -> bool {
        matches!(self, Self::Expr(..))
    }

    /// Returns `true` if the statement is [`Local`].
    ///
    /// [`Local`]: Statement::Local
    #[must_use]
    #[allow(dead_code)]
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local(..))
    }

    /// Where the statement ends, which is where the temporaries it needed are dropped: its
    /// `;` when the span of that is known, and otherwise the statement as a whole.
    pub fn end_span(&self) -> Span {
        match self {
            Statement::Local(local) => local.span.clone(),
            Statement::Expr(_, Some(semi)) => semi.spans[0].clone(),
            Statement::Expr(expression, None) => expression.span.clone(),
        }
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(match self {
            Statement::Local(local) => {
                Statement::Local(Box::new(local.substitute_params(context)?))
            }
            Statement::Expr(expression, semi_token) => Statement::Expr(
                Box::new(expression.substitute_params(context)?),
                semi_token.clone(),
            ),
        })
    }

    #[allow(dead_code)]
    pub fn as_local(&self) -> Option<&Local> {
        if let Self::Local(v) = self {
            Some(v)
        } else {
            None
        }
    }
}
