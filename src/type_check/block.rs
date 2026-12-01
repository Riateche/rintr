use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        scoped,
        type_check::{context::AnalysisContext, expression::Expression, statement::Statement},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct Block {
    pub statements: Vec<Statement>,
    /// Span of the closing brace, which the `()` of a block with no tail expression is
    /// reported against.
    pub close_brace: Span,
}

impl Block {
    #[allow(dead_code)]
    pub fn from_expression(expression: Expression) -> Block {
        Block {
            close_brace: expression.span.clone(),
            statements: vec![Statement::Expr(Box::new(expression), None)],
        }
    }

    pub fn new(node: &scoped::Block, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut statements = Vec::with_capacity(node.statements.len());
        for statement in &node.statements {
            statements.push(Statement::new(statement, context)?);
        }
        Ok(Self {
            statements,
            close_brace: node.close_brace.clone(),
        })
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
            close_brace: self.close_brace.clone(),
        })
    }
}
