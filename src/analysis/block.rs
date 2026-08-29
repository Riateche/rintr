use {
    crate::{
        analysis::{
            PopulateStackSpaceContext, context::AnalysisContext, expression::Expression,
            pattern::PatternKind, statement::Statement,
        },
        context::InterpreterContext,
        error::{ErrorLevel, Result},
        execution::{BreakRequest, ExecutionContext, ExpressionOutput, MemoryRef, ReturnRequest},
        pass_control_flow,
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

    pub fn execute(
        &self,
        context: &mut ExecutionContext<'_, '_>,
        output_memory: &MemoryRef,
    ) -> Result<ExpressionOutput> {
        let mut result = self.execute_statements2(context);
        // Note: `value` is likely stored within the block's stack space
        // that will be erased. Thus, we have to move it to the output memory.
        match &mut result {
            Ok(ExpressionOutput::Value(value)) => {
                output_memory.set_from(value)?;
                *value = output_memory.clone();
            }
            Ok(ExpressionOutput::Break(BreakRequest {
                value: Some(value), ..
            })) => {
                output_memory.set_from(value)?;
                *value = output_memory.clone();
            }
            Ok(ExpressionOutput::Return(ReturnRequest {
                value: Some(value), ..
            })) => {
                output_memory.set_from(value)?;
                *value = output_memory.clone();
            }
            _ => (),
        }

        // Locals go out of scope with the block. Dropping the frame's handles is what
        // releases the borrows they hold, so a `&mut` taken inside a block does not
        // outlive it, and a loop body starts each iteration with its locals unset.
        // TODO: mark memory as unset
        for statement in &self.statements {
            if let Statement::Local(local) = statement {
                local.pattern().try_for_each_pattern(&mut |pattern| {
                    if let PatternKind::NewBinding(pattern) = pattern.kind() {
                        context.frame.local_memory(pattern.ident())?.unset()?;
                    }
                    Ok(())
                })?;
            }
        }
        result
    }

    pub fn execute_statements2(
        &self,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<ExpressionOutput> {
        let mut result = MemoryRef::empty();
        let last_index = self.statements.len().saturating_sub(1);
        for (index, statement) in self.statements.iter().enumerate() {
            let value = match statement {
                Statement::Local(local) => {
                    pass_control_flow!(local.execute(context)?);
                    MemoryRef::empty()
                }
                Statement::Expr(expression, semi) => {
                    let value = pass_control_flow!(expression.execute(context)?);
                    if semi.is_none() {
                        value
                    } else {
                        MemoryRef::empty()
                    }
                }
                Statement::Drop(local) => {
                    context.frame.local_memory(local)?.unset()?;
                    MemoryRef::empty()
                }
            };
            // TODO: mark memory as unset
            // Exiting early skips this, but then the whole frame is about to go away.
            // context.frame.on_end_of_statement();
            if index == last_index {
                result = value;
            }
        }
        Ok(ExpressionOutput::Value(result))
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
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

    pub fn try_for_each_expression<F>(&mut self, f: &mut F) -> Result<()>
    where
        F: FnMut(&mut Expression) -> Result<()>,
    {
        for statement in &mut self.statements {
            match statement {
                Statement::Local(local) => local.try_for_each_expression(f)?,
                Statement::Expr(expression, _) => expression.try_for_each_expression(f)?,
                Statement::Drop(_) => {}
            }
        }
        Ok(())
    }

    pub fn populate_stack_space(
        &mut self,
        context: &mut PopulateStackSpaceContext<'_>,
    ) -> Result<()> {
        for statement in &mut self.statements {
            match statement {
                Statement::Local(local) => local.populate_stack_space(context)?,
                Statement::Expr(expression, _) => expression.populate_stack_space(context)?,
                Statement::Drop(_) => {}
            }
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn with_temps_and_drops(&self, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut output = Block {
            statements: Vec::new(),
            syn_repr: self.syn_repr.clone(),
        };
        for (i, statement) in self.statements.iter().enumerate() {
            output
                .statements
                .extend(statement.with_temps_and_drops(context, i == self.statements.len() - 1)?);
        }
        // All locals declared within the block are dropped at the end of the block.
        let mut drops = Vec::new();
        for statement in &output.statements {
            if let Statement::Local(local) = statement {
                local.pattern.for_each_pattern(&mut |pattern| {
                    if let PatternKind::NewBinding(pattern) = pattern.kind() {
                        drops.push(Statement::Drop(pattern.ident().clone()));
                    }
                });
            }
        }
        output.statements.extend(drops);

        Ok(output)
    }
}
