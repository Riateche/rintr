//! Lowering an analysed body to the representation execution runs on.
//!
//! Analysis leaves a tree that still looks like its own input. This turns it into
//! [`executable::Body`]: every eagerly evaluated operand becomes a place, every value gets a
//! destination, value-bearing exits become an assignment followed by a plain jump, and
//! drop statements are inserted where needed.
//!
//! Three rules drive the whole pass:
//!
//! * **Lift eager operands, leave lazy ones nested.** A sub-expression that always runs is
//!   hoisted into a temporary binding before the statement. One that runs conditionally -- an
//!   `if` branch, the right side of `&&`, a match arm -- stays where it is, because hoisting
//!   it would evaluate something the program meant to skip.
//! * **Places are not values.** A local, a field of one, an index into one, or a deref is
//!   already somewhere; using it as an operand names it rather than copying it. This is what
//!   keeps `x.field = v` and `&mut x` working.
//! * **Every value has a destination chosen by the caller.** `lower_into` writes into a place
//!   the caller picked; `lower_operand` picks a temporary when the caller only needs to read.

use {
    crate::{
        Context,
        analysis::{
            ConstBody, FunctionBody, LocalBindingIdent,
            block::Block,
            local::{Local, LocalInitValue},
            pattern::{Pattern, PatternKind},
            statement::Statement,
        },
        bail, ensure,
        error::{Error, ErrorId, ErrorLevel, Result},
        executable::{self, Place},
        execution::Label,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::fmt::Display,
    syn::{Ident, spanned::Spanned},
};

/// A loop that `break` / `continue` can target.
struct LoopFrame {
    label: Option<Label>,
    /// Where a `break` with a value writes it, if the loop produces one.
    output: Option<Place>,
    /// True while this loop's own `while` condition is being lowered.
    ///
    /// An unlabelled `break` or `continue` is not permitted in `while` condition.
    in_condition: bool,
}

pub struct LoweringContext {
    locals: IndexMap<LocalBindingIdent, Type>,
    next_temp_id: u64,
    loops: Vec<LoopFrame>,
    return_place: Place,
    /// Temporaries created by the statement currently being lowered, innermost last.
    ///
    /// A temporary belongs to the statement that needed it, so nested statements get their
    /// own scope and a temporary is dropped once, at the right boundary.
    temp_scopes: Vec<Vec<LocalBindingIdent>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JumpKind {
    Break,
    Continue,
}

impl Display for JumpKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JumpKind::Break => write!(f, "break"),
            JumpKind::Continue => write!(f, "continue"),
        }
    }
}

impl LoweringContext {
    pub fn new(locals: IndexMap<LocalBindingIdent, Type>, return_place: LocalBindingIdent) -> Self {
        Self {
            locals,
            next_temp_id: 0,
            loops: Vec::new(),
            return_place: Place::local(return_place),
            temp_scopes: Vec::new(),
        }
    }

    pub fn locals(self) -> IndexMap<LocalBindingIdent, Type> {
        self.locals
    }

    pub fn return_place(&self) -> &Place {
        &self.return_place
    }

    // TODO: rename to _temp, remove temp creation from analysis context
    /// A fresh local to hold one intermediate value.
    ///
    /// Named `_lowN` so it cannot be confused with the `_tempN` locals the analysis fixpoint
    /// creates, which are a different mechanism.
    pub fn new_temp(&mut self, span: Span, type_: Type) -> LocalBindingIdent {
        self.next_temp_id += 1;
        let local = LocalBindingIdent::new(Ident::new(&format!("_low{}", self.next_temp_id), span));
        self.locals.insert(local.clone(), type_);
        if let Some(scope) = self.temp_scopes.last_mut() {
            scope.push(local.clone());
        }
        local
    }

    pub fn push_temp_scope(&mut self) {
        self.temp_scopes.push(Vec::new());
    }

    /// The temporaries the current statement created, in creation order.
    pub fn pop_temp_scope(&mut self) -> Result<Vec<LocalBindingIdent>> {
        self.temp_scopes
            .pop()
            .context(ErrorLevel::Detailed, "no temporary scope to pop")
    }

    /// The loop a `break` or `continue` targets, and the error if there is not one.
    fn jump_target(
        &self,
        label: Option<&Label>,
        kind: JumpKind,
        spanned: &impl Spanned,
        error_level: ErrorLevel,
    ) -> Result<&LoopFrame> {
        let frame = match label {
            Some(label) => self
                .loops
                .iter()
                .rev()
                .find(|frame| frame.label.as_ref().is_some_and(|frame| frame == label)),
            None => self.loops.last(),
        };
        let frame = frame.ok_or_else(|| {
            let id = match kind {
                JumpKind::Break => ErrorId::BreakOutsideLoop,
                JumpKind::Continue => ErrorId::ContinueOutsideLoop,
            };
            Error::new(
                id,
                spanned,
                format!("`{kind}` outside of a loop or labeled block"),
                format!("cannot `{kind}` outside of a loop or labeled block"),
                error_level,
            )
        })?;
        if label.is_none() && frame.in_condition {
            let id = match kind {
                JumpKind::Break => ErrorId::BreakWithoutLabelInCondition,
                JumpKind::Continue => ErrorId::ContinueWithoutLabelInCondition,
            };
            bail!(Error::new(
                id,
                spanned,
                format!("`{kind}` with no label in the condition of a `while` loop"),
                format!("unlabeled `{kind}` in the condition of a `while` loop"),
                error_level,
            ));
        }
        Ok(frame)
    }

    /// Where a `break` targeting `label` writes its value, if that loop produces one.
    pub fn loop_output(
        &self,
        label: Option<&Label>,
        spanned: &impl Spanned,
        error_level: ErrorLevel,
    ) -> Result<Option<Place>> {
        Ok(self
            .jump_target(label, JumpKind::Break, spanned, error_level)?
            .output
            .clone())
    }

    /// Check that a `continue` has a loop to go back to.
    pub fn check_continue(
        &self,
        label: Option<&Label>,
        spanned: &impl Spanned,
        error_level: ErrorLevel,
    ) -> Result<()> {
        self.jump_target(label, JumpKind::Continue, spanned, error_level)?;
        Ok(())
    }

    pub fn push_loop(&mut self, label: Option<Label>, output: Option<Place>) {
        self.loops.push(LoopFrame {
            label,
            output,
            in_condition: false,
        });
    }

    /// Push the loop a `while` is being built from, while its condition is lowered.
    pub fn push_while_condition(&mut self, label: Option<Label>) {
        self.loops.push(LoopFrame {
            label,
            output: None,
            in_condition: true,
        });
    }

    /// The condition is done; the loop is now an ordinary jump target.
    pub fn end_while_condition(&mut self) -> Result<()> {
        self.loops
            .last_mut()
            .context(ErrorLevel::Detailed, "no loop to leave the condition of")?
            .in_condition = false;
        Ok(())
    }

    pub fn pop_loop(&mut self) -> Result<()> {
        self.loops
            .pop()
            .context(ErrorLevel::Detailed, "no loop to pop")?;
        Ok(())
    }

    /// Every scope and loop pushed must have been popped by the time the body is done.
    fn ensure_balanced(&self) -> Result<()> {
        ensure!(
            self.temp_scopes.is_empty(),
            ErrorLevel::Detailed,
            "{} temporary scope(s) left open after lowering",
            self.temp_scopes.len()
        );
        ensure!(
            self.loops.is_empty(),
            ErrorLevel::Detailed,
            "{} loop(s) left open after lowering",
            self.loops.len()
        );
        Ok(())
    }

    /// Lower a block, writing its value -- the value of its trailing expression -- into
    /// `destination` when it has one.
    pub fn lower_block(
        &mut self,
        block: &Block,
        destination: Option<&Place>,
    ) -> Result<executable::Block> {
        let mut out = Vec::new();
        let last_index = block.statements.len().checked_sub(1);
        for (index, statement) in block.statements.iter().enumerate() {
            let is_last = Some(index) == last_index;
            self.lower_statement(statement, is_last, destination, &mut out)?;
        }

        // Locals declared here die here. Reverse declaration order, so a binding is dropped
        // before anything it was built from.
        let mut declared = Vec::new();
        for statement in &block.statements {
            if let Statement::Local(local) = statement {
                collect_bindings(&local.pattern, &mut declared);
            }
        }
        for local in declared.into_iter().rev() {
            out.push(executable::Statement::Drop(local));
        }
        Ok(executable::Block::new(out))
    }

    fn lower_statement(
        &mut self,
        statement: &Statement,
        is_last: bool,
        destination: Option<&Place>,
        out: &mut Vec<executable::Statement>,
    ) -> Result<()> {
        // Temporaries live until the end of the statement that created them.
        self.push_temp_scope();
        let result = self.lower_statement_inner(statement, is_last, destination, out);
        let temporaries = self.pop_temp_scope();
        result?;
        let temporaries = temporaries?;
        for local in temporaries.into_iter().rev() {
            out.push(executable::Statement::Drop(local));
        }
        Ok(())
    }

    fn lower_statement_inner(
        &mut self,
        statement: &Statement,
        is_last: bool,
        destination: Option<&Place>,
        out: &mut Vec<executable::Statement>,
    ) -> Result<()> {
        match statement {
            Statement::Local(local) => self.lower_local(local, out),
            Statement::Expr(expression, semi) => {
                // The trailing expression of a block is its value; anything else runs for
                // its effects, and whatever it produces is discarded.
                let is_tail = is_last && semi.is_none();
                let destination = if is_tail { destination } else { None };
                expression.lower_into(self, destination, out)
            }
            // Analysis never produces these; they exist for the disabled temp/drop pass.
            Statement::Drop(local) => {
                out.push(executable::Statement::Drop(local.clone()));
                Ok(())
            }
        }
    }

    fn lower_local(&mut self, local: &Local, out: &mut Vec<executable::Statement>) -> Result<()> {
        let Some(init) = &local.init_value else {
            // A `let x;` with no initializer binds nothing yet; the assignment that
            // initializes it is a separate statement.
            return Ok(());
        };
        let init = match init {
            LocalInitValue::Expression(expression) => expression,
            // Arguments are `Body::arguments`, not statements.
            LocalInitValue::Argument(_) => return Ok(()),
        };

        // `let ... else` is refutable, so it always needs a `Bind` -- Rust rejects it for a
        // pattern that cannot fail.
        let else_block = match &local.diverge {
            Some(diverge) => {
                let mut else_out = Vec::new();
                diverge.lower_into(self, None, &mut else_out)?;
                Some(executable::Block::new(else_out))
            }
            None => None,
        };

        // A single binding is the common case and deserves the direct form: `x = ..` rather
        // than a temporary plus a destructuring bind.
        if else_block.is_none()
            && let PatternKind::NewBinding(binding) = local.pattern.kind()
        {
            let place = Place::local(binding.ident().clone());
            return init.lower_into(self, Some(&place), out);
        }
        let source = init.lower_operand(self, out)?;
        let pattern = local.pattern.lower(self, out)?;
        out.push(executable::Statement::Bind {
            pattern: Box::new(pattern),
            source,
            else_block,
        });
        Ok(())
    }
}

fn collect_bindings(pattern: &Pattern, out: &mut Vec<LocalBindingIdent>) {
    pattern.for_each_pattern(&mut |pattern| {
        if let PatternKind::NewBinding(binding) = pattern.kind() {
            out.push(binding.ident().clone());
        }
    });
}

impl FunctionBody {
    /// Lower this body to the representation execution runs on.
    ///
    /// Arguments become [`executable::Body::arguments`] rather than statements, and the
    /// return local becomes the body's return place -- so `return x` and the trailing
    /// expression both resolve to an assignment to it.
    pub fn lower(&self) -> Result<executable::Body> {
        let mut ctx = LoweringContext::new(self.locals().clone(), self.return_local().clone());

        // The resolver prepends one `Local` per argument, in declaration order.
        let mut arguments = Vec::new();
        for statement in &self.block().statements {
            let Statement::Local(local) = statement else {
                break;
            };
            if !matches!(local.init_value, Some(LocalInitValue::Argument(_))) {
                break;
            }
            let PatternKind::NewBinding(binding) = local.pattern.kind() else {
                bail!(
                    ErrorLevel::Detailed,
                    "an argument bound by a pattern is not supported yet"
                );
            };
            arguments.push(binding.ident().clone());
        }

        let return_place = ctx.return_place().clone();
        let block = ctx.lower_block(self.block(), Some(&return_place))?;
        ctx.ensure_balanced()?;
        let return_local = self.return_local().clone();
        executable::Body::new(
            self.syn_repr().ident().clone(),
            ctx.locals(),
            arguments,
            return_local,
            block,
        )
    }
}

impl ConstBody {
    /// Lower this const to the representation execution runs on.
    ///
    /// A const is a body with no arguments whose whole content is one expression, assigned
    /// to the return place. Temporaries the expression needs are dropped after it, like any
    /// other statement's.
    pub fn lower(&self) -> Result<executable::Body> {
        let mut ctx = LoweringContext::new(self.locals().clone(), self.return_local().clone());
        let return_place = ctx.return_place().clone();

        let mut statements = Vec::new();
        ctx.push_temp_scope();
        let result = self
            .expression()
            .lower_into(&mut ctx, Some(&return_place), &mut statements);
        let temporaries = ctx.pop_temp_scope()?;
        result?;
        for local in temporaries.into_iter().rev() {
            statements.push(executable::Statement::Drop(local));
        }

        ctx.ensure_balanced()?;
        let return_local = self.return_local().clone();
        executable::Body::new(
            self.syn_repr().ident().clone(),
            ctx.locals(),
            Vec::new(),
            return_local,
            executable::Block::new(statements),
        )
    }
}
