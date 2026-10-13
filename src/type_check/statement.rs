use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        scoped,
        type_check::{context::AnalysisContext, expression::Expression, local::Local},
    },
    serde::{Deserialize, Serialize},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Statement {
    Local(Box<Local>),
    /// An expression statement, and whether it ends in a semicolon.
    ///
    /// Only the presence of the semicolon matters -- it decides whether the expression is the
    /// block's value -- so the token itself is not kept.
    Expr(Box<Expression>, HasSemi),
}

/// Whether an expression statement ends in a semicolon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HasSemi(pub bool);

impl HasSemi {
    pub fn is_none(self) -> bool {
        !self.0
    }
}

impl Statement {
    pub fn new(
        node: &scoped::Stmt,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Option<Statement>> {
        match node {
            scoped::Stmt::Local(local) => {
                Ok(Some(Self::Local(Box::new(Local::new(local, context)?))))
            }
            // An item declared in a block has its own scope and namespace entry, both made
            // during scope initialization. There is nothing to analyse here.
            scoped::Stmt::Item => Ok(None),
            scoped::Stmt::Expr { expr, has_semi } => Ok(Some(Self::Expr(
                Box::new(Expression::new(expr, context)?),
                HasSemi(*has_semi),
            ))),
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

    pub fn as_expr(&self) -> Option<(&Expression, HasSemi)> {
        match self {
            Statement::Local(_) => None,
            Statement::Expr(expression, semi) => Some((expression, *semi)),
        }
    }

    pub fn as_expr_mut(&mut self) -> Option<(&mut Expression, HasSemi)> {
        match self {
            Statement::Local(_) => None,
            Statement::Expr(expression, semi) => Some((expression, *semi)),
        }
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(match self {
            Statement::Local(local) => {
                Statement::Local(Box::new(local.substitute_params(context)?))
            }
            Statement::Expr(expression, semi) => {
                Statement::Expr(Box::new(expression.substitute_params(context)?), *semi)
            }
        })
    }
}
