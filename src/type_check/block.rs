use {
    super::local::LocalInitValue,
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        scoped,
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression, statement::Statement},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

/// Where the value a block reaches its end with comes from.
enum ReturnedValue<'a> {
    /// A statement diverges, so the block never reaches its end: `fn f() -> u32 {
    /// return 1; }` is not a block of type `()`. Its type is `Never`, reported against
    /// that statement -- unless it is a labeled block, whose type its `break`s decide.
    Diverging(&'a Expression),
    /// The block ends in an expression with no semicolon.
    Expr { index: usize, expr: &'a Expression },
    /// The block ends in a statement, so it produces `()`.
    Unit,
}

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
        let mut statements = Vec::new();
        for statement in &node.statements {
            if let Some(statement) = Statement::new(statement, context)? {
                statements.push(statement);
            }
        }
        Ok(Self {
            statements,
            close_brace: node.close_brace.clone(),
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
        // The tail expression is the only place a function body hands a value back
        // implicitly. A `return` inside it goes to the enclosing function, and a `break`
        // to the loop or labeled block it names, and each of those checks itself against
        // its own destination.
        if let Some((return_type, return_type_span)) = require_return_type
            && !self.coerce_returned_expr(context, return_type)?
        {
            let (type_, span) = self.returned_expr_type();
            context.equalize_types(&type_, &span, return_type, Some(return_type_span))?;
        }
        Ok(())
    }

    fn returned_value(&self) -> ReturnedValue<'_> {
        if let Some(expr) = self
            .statements
            .iter()
            .filter_map(|statement| statement.as_expr())
            .map(|(expr, _semi)| expr)
            .find(|expr| expr.type_().is_never())
        {
            return ReturnedValue::Diverging(expr);
        }
        self.statements
            .iter()
            .enumerate()
            .next_back()
            .and_then(|(index, statement)| {
                let (expr, semi) = statement.as_expr()?;
                semi.is_none()
                    .then_some(ReturnedValue::Expr { index, expr })
            })
            .unwrap_or(ReturnedValue::Unit)
    }

    /// The expression the block reaches its end with, when there is one to rewrite.
    ///
    /// `None` if the block that has no final expression or diverges.
    fn returned_expr_mut(&mut self) -> Option<&mut Expression> {
        let ReturnedValue::Expr { index, .. } = self.returned_value() else {
            return None;
        };
        self.statements
            .get_mut(index)?
            .as_expr_mut()
            .map(|(expr, _semi)| expr)
    }

    /// Coerce the value the block produces to the type the block is required to have.
    ///
    /// A tail expression is a coercion site, like an argument or the initializer of an
    /// ascribed `let`. For example, `fn f() -> *const T { g() }` where `g` returns `*mut T`
    /// is accepted.
    ///
    /// Returns `true` when the caller has to leave the two types alone for this round. See
    /// [`AnalysisContext::may_still_coerce`].
    fn coerce_returned_expr(
        &mut self,
        context: &mut AnalysisContext<'_>,
        return_type: &Type,
    ) -> Result<bool> {
        let Some(expr) = self.returned_expr_mut() else {
            return Ok(false);
        };
        context.coerce(expr, return_type)
    }

    pub fn returned_expr_type(&self) -> (Type, Span) {
        match self.returned_value() {
            ReturnedValue::Diverging(expr) => (Type::Never, expr.span.clone()),
            ReturnedValue::Expr { expr, .. } => (expr.type_().clone(), expr.span.clone()),
            ReturnedValue::Unit => (Type::UNIT, self.close_brace.clone()),
        }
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

    #[allow(dead_code)]
    pub fn visit_expressions(
        &self,
        visitor: &mut impl FnMut(&Expression) -> Result<()>,
    ) -> Result<()> {
        for statement in &self.statements {
            match statement {
                Statement::Local(local) => {
                    if let Some(init_value) = &local.init_value {
                        match init_value {
                            LocalInitValue::Expression(expression) => {
                                expression.visit_expressions(visitor)?
                            }
                            LocalInitValue::Argument(_) => {}
                        }
                    }
                    if let Some(diverge) = &local.diverge {
                        diverge.visit_expressions(visitor)?;
                    }
                }
                Statement::Expr(expression, _) => expression.visit_expressions(visitor)?,
            }
        }
        Ok(())
    }

    pub fn visit_expressions_mut(
        &mut self,
        visitor: &mut impl FnMut(&mut Expression) -> Result<()>,
    ) -> Result<()> {
        for statement in &mut self.statements {
            match statement {
                Statement::Local(local) => {
                    if let Some(init_value) = &mut local.init_value {
                        match init_value {
                            LocalInitValue::Expression(expression) => {
                                expression.visit_expressions_mut(visitor)?
                            }
                            LocalInitValue::Argument(_) => {}
                        }
                    }
                    if let Some(diverge) = &mut local.diverge {
                        diverge.visit_expressions_mut(visitor)?;
                    }
                }
                Statement::Expr(expression, _) => expression.visit_expressions_mut(visitor)?,
            }
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn visit_blocks(&self, visitor: &mut impl FnMut(&Block) -> Result<()>) -> Result<()> {
        visitor(self)?;
        for statement in &self.statements {
            match statement {
                Statement::Local(local) => {
                    if let Some(init_value) = &local.init_value {
                        match init_value {
                            LocalInitValue::Expression(expression) => {
                                expression.visit_blocks(visitor)?
                            }
                            LocalInitValue::Argument(_) => {}
                        }
                    }
                    if let Some(diverge) = &local.diverge {
                        diverge.visit_blocks(visitor)?;
                    }
                }
                Statement::Expr(expression, _) => expression.visit_blocks(visitor)?,
            }
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn visit_blocks_mut(
        &mut self,
        visitor: &mut impl FnMut(&mut Block) -> Result<()>,
    ) -> Result<()> {
        visitor(self)?;
        for statement in &mut self.statements {
            match statement {
                Statement::Local(local) => {
                    if let Some(init_value) = &mut local.init_value {
                        match init_value {
                            LocalInitValue::Expression(expression) => {
                                expression.visit_blocks_mut(visitor)?
                            }
                            LocalInitValue::Argument(_) => {}
                        }
                    }
                    if let Some(diverge) = &mut local.diverge {
                        diverge.visit_blocks_mut(visitor)?;
                    }
                }
                Statement::Expr(expression, _) => expression.visit_blocks_mut(visitor)?,
            }
        }
        Ok(())
    }
}
