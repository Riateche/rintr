//! Lowering an analysed body to the representation execution runs on.
//!
//! Analysis leaves a tree that still looks like its own input. This turns it into
//! [`execution::Body`]: every eagerly evaluated operand becomes a place, every value gets a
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
        Context, bail,
        borrow_check::{Ascription, Declared, check_body},
        ensure,
        error::{Error, ErrorId, ErrorLevel, Result},
        execution::{self, Place},
        infer::has_regions,
        packages::Definitions,
        type_::Type,
        type_check::{
            ConstBody, FunctionBody, Label, LocalId,
            block::Block,
            collect_init_flags,
            expression::{Expression, ExpressionKind},
            local::{Local, LocalInitValue},
            pattern::{Pattern, PatternKind},
            statement::Statement,
        },
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::{
        collections::{HashMap, HashSet},
        fmt::Display,
    },
    syn::{Ident, spanned::Spanned},
};

/// A loop or labeled block that `break` / `continue` can target.
struct JumpFrame {
    label: Option<Label>,
    /// Where a `break` with a value writes it, if the construct produces one.
    output: Option<Place>,
    /// True while this loop's own `while` condition is being lowered.
    ///
    /// An unlabelled `break` or `continue` is not permitted in `while` condition.
    in_condition: bool,
    /// True for a labeled block, which is left only by a `break` that names its label and
    /// cannot be `continue`d at all.
    is_labeled_block: bool,
}

pub struct LoweringContext<'a> {
    definitions: Definitions<'a>,
    locals: IndexMap<LocalId, Type>,
    next_temp_id: u64,
    jump_frames: Vec<JumpFrame>,
    return_local: LocalId,
    return_place: Place,
    /// Temporaries created by the statement currently being lowered, innermost last.
    ///
    /// A temporary belongs to the statement that needed it, so nested statements get their
    /// own scope and a temporary is dropped once, at the right boundary.
    temp_scopes: Vec<Vec<LocalId>>,
    /// The expressions a `let` extends the temporary of, each with the position in
    /// `extended_temporaries` of the statement the `let` is. See [`mark_extending`].
    extended: HashMap<*const Expression, usize>,
    /// Per statement being lowered, innermost last: the temporaries it made that outlive it,
    /// and are dropped with the locals of the block it is in.
    extended_temporaries: Vec<Vec<LocalId>>,
    /// The locals made here rather than declared in the source.
    generated: HashSet<LocalId>,
    /// The types written in the body, for the borrow checker.
    ascriptions: Vec<Ascription>,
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

impl<'a> LoweringContext<'a> {
    pub fn new(
        definitions: Definitions<'a>,
        mut locals: IndexMap<LocalId, Type>,
        return_type: Type,
        return_span: Span,
    ) -> Self {
        let return_local = LocalId::new(Ident::new("_return", return_span));
        locals.insert(return_local.clone(), return_type);
        Self {
            definitions,
            locals,
            next_temp_id: 0,
            jump_frames: Vec::new(),
            return_place: Place::local(return_local.clone()),
            return_local: return_local.clone(),
            temp_scopes: Vec::new(),
            extended: HashMap::new(),
            extended_temporaries: Vec::new(),
            generated: HashSet::from([return_local]),
            ascriptions: Vec::new(),
        }
    }

    /// Every local of the body with its type, and which of them were made by lowering.
    pub fn into_locals(self) -> (IndexMap<LocalId, Type>, HashSet<LocalId>) {
        (self.locals, self.generated)
    }

    /// Tell the borrow checker that `type_` is written in the source as the type of the
    /// value in `local`, or of a value that has no local of its own.
    pub fn ascribe(&mut self, local: Option<LocalId>, type_: &Type, span: &Span) {
        // Only the lifetimes are of use: the rest is the type the local has anyway.
        if has_regions(type_) {
            self.ascriptions.push(Ascription {
                local,
                type_: type_.clone(),
                span: span.clone(),
            });
        }
    }

    fn take_ascriptions(&mut self) -> Vec<Ascription> {
        std::mem::take(&mut self.ascriptions)
    }

    pub fn return_place(&self) -> &Place {
        &self.return_place
    }

    /// A fresh local to hold one intermediate value.
    pub fn new_temp(&mut self, span: Span, type_: Type) -> LocalId {
        self.next_temp_id += 1;
        let local = LocalId::new(Ident::new(&format!("_low{}", self.next_temp_id), span));
        self.locals.insert(local.clone(), type_);
        self.generated.insert(local.clone());
        if let Some(scope) = self.temp_scopes.last_mut() {
            scope.push(local.clone());
        }
        local
    }

    /// A fresh label, for a jump that lowering puts in itself.
    pub fn new_label(&mut self, span: Span) -> Label {
        self.next_temp_id += 1;
        Label::generated(Ident::new(&format!("_if{}", self.next_temp_id), span))
    }

    /// A fresh local to receive an argument bound by a pattern. Unlike a temporary, it lives
    /// as long as the function body.
    fn new_argument(&mut self, span: Span, type_: Type) -> LocalId {
        self.next_temp_id += 1;
        let local = LocalId::new(Ident::new(&format!("_arg{}", self.next_temp_id), span));
        self.locals.insert(local.clone(), type_);
        self.generated.insert(local.clone());
        local
    }

    /// Move an existing temporary into the current scope, which keeps it alive for longer
    /// than the scope it was created in. The caller has taken it out of that one.
    pub fn adopt_temp(&mut self, local: LocalId) {
        if let Some(scope) = self.temp_scopes.last_mut() {
            scope.push(local);
        }
    }

    /// Keep the temporary `local`, made for the value of `expression`, to the end of the
    /// block if a `let` extends it: move it out of the statement it would be dropped with.
    pub fn extend_temporary(&mut self, expression: &Expression, local: &LocalId) {
        let Some(&statement) = self.extended.get(&(expression as *const Expression)) else {
            return;
        };
        for scope in self.temp_scopes.iter_mut().rev() {
            // Not there for anything but a temporary: a variable is dropped by its block
            // already.
            if let Some(position) = scope.iter().position(|temporary| temporary == local) {
                scope.remove(position);
                if let Some(extended) = self.extended_temporaries.get_mut(statement) {
                    extended.push(local.clone());
                }
                return;
            }
        }
    }

    pub fn push_temp_scope(&mut self) {
        self.temp_scopes.push(Vec::new());
    }

    /// The temporaries the current statement created, in creation order.
    pub fn pop_temp_scope(&mut self) -> Result<Vec<LocalId>> {
        self.temp_scopes
            .pop()
            .context(ErrorLevel::Detailed, "no temporary scope to pop")
    }

    /// The loop or labeled block a `break` or `continue` targets, and the error if there
    /// is not one.
    fn jump_target(
        &self,
        label: Option<&Label>,
        kind: JumpKind,
        spanned: &impl Spanned,
        error_level: ErrorLevel,
    ) -> Result<&JumpFrame> {
        let frame = match label {
            Some(label) => self
                .jump_frames
                .iter()
                .rev()
                .find(|frame| frame.label.as_ref().is_some_and(|frame| frame == label)),
            None => self.jump_frames.last(),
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
        // A jump with no label goes to the innermost construct, and that one is not
        // allowed to be a labeled block: an unlabeled jump may not leave one, nor cross it
        // on its way to a loop further out.
        if label.is_none() && frame.is_labeled_block {
            let id = match kind {
                JumpKind::Break => ErrorId::BreakWithoutLabelInLabeledBlock,
                JumpKind::Continue => ErrorId::ContinueWithoutLabelInLabeledBlock,
            };
            bail!(Error::new(
                id,
                spanned,
                format!("unlabeled `{kind}` inside of a labeled block"),
                format!(
                    "`{kind}` statements that would diverge to or \
                     through a labeled block need to bear a label"
                ),
                error_level,
            ));
        }
        // A labeled block runs once, so there is nothing to go back to.
        if kind == JumpKind::Continue && frame.is_labeled_block {
            bail!(Error::new(
                ErrorId::ContinuePointingToLabeledBlock,
                spanned,
                "`continue` pointing to a labeled block",
                "labeled blocks cannot be `continue`d",
                error_level,
            ));
        }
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

    /// Where a `break` targeting `label` writes its value, if that construct produces one.
    pub fn break_output(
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
        self.jump_frames.push(JumpFrame {
            label,
            output,
            in_condition: false,
            is_labeled_block: false,
        });
    }

    /// Push a labeled block: `break 'a x` writes to `output` and jumps to its end.
    pub fn push_labeled_block(&mut self, label: Label, output: Option<Place>) {
        self.jump_frames.push(JumpFrame {
            label: Some(label),
            output,
            in_condition: false,
            is_labeled_block: true,
        });
    }

    /// Push the loop a `while` is being built from, while its condition is lowered.
    pub fn push_while_condition(&mut self, label: Option<Label>) {
        self.jump_frames.push(JumpFrame {
            label,
            output: None,
            in_condition: true,
            is_labeled_block: false,
        });
    }

    /// The condition is done; the loop is now an ordinary jump target.
    pub fn end_while_condition(&mut self) -> Result<()> {
        self.jump_frames
            .last_mut()
            .context(ErrorLevel::Detailed, "no loop to leave the condition of")?
            .in_condition = false;
        Ok(())
    }

    pub fn pop_jump_frame(&mut self) -> Result<()> {
        self.jump_frames
            .pop()
            .context(ErrorLevel::Detailed, "no loop or labeled block to pop")?;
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
            self.jump_frames.is_empty(),
            ErrorLevel::Detailed,
            "{} loop(s) or labeled block(s) left open after lowering",
            self.jump_frames.len()
        );
        Ok(())
    }

    /// Lower a block, writing its value -- the value of its trailing expression -- into
    /// `destination` when it has one.
    pub fn lower_block(
        &mut self,
        block: &Block,
        destination: Option<&Place>,
    ) -> Result<execution::Block> {
        self.lower_statements(
            &block.statements,
            destination,
            Vec::new(),
            Vec::new(),
            block.close_brace.clone(),
        )
    }

    /// Lower `statements` as a block that starts with the already lowered `out` and already
    /// declared `declared`, and ends at `scope_end`.
    fn lower_statements(
        &mut self,
        statements: &[Statement],
        destination: Option<&Place>,
        mut out: Vec<execution::Statement>,
        mut declared: Vec<LocalId>,
        scope_end: Span,
    ) -> Result<execution::Block> {
        let last_index = statements.len().checked_sub(1);
        // Locals declared here die here. Reverse declaration order, so a binding is dropped
        // before anything it was built from -- such as a temporary its `let` extended, which
        // is why those come before the bindings of the same statement.
        for (index, statement) in statements.iter().enumerate() {
            let is_last = Some(index) == last_index;
            self.extended_temporaries.push(Vec::new());
            let result = self.lower_statement(statement, is_last, destination, &mut out);
            let extended = self.extended_temporaries.pop();
            result?;
            declared.extend(extended.into_iter().flatten());
            if let Statement::Local(local) = statement {
                collect_bindings(&local.pattern, &mut declared);
            }
        }
        Ok(execution::Block::new(out, declared, scope_end))
    }

    fn lower_statement(
        &mut self,
        statement: &Statement,
        is_last: bool,
        destination: Option<&Place>,
        out: &mut Vec<execution::Statement>,
    ) -> Result<()> {
        // Temporaries live until the end of the statement that created them.
        self.push_temp_scope();
        let mut out_statements = Vec::new();
        let result =
            self.lower_statement_inner(statement, is_last, destination, &mut out_statements);
        let temporaries = self.pop_temp_scope();
        result?;
        let temporaries = temporaries?;
        if temporaries.is_empty() {
            out.extend(out_statements);
        } else {
            out.push(execution::Statement::TemporaryFrame {
                statements: out_statements,
                temporaries,
                scope_end: statement.end_span(),
            });
        }
        Ok(())
    }

    fn lower_statement_inner(
        &mut self,
        statement: &Statement,
        is_last: bool,
        destination: Option<&Place>,
        out: &mut Vec<execution::Statement>,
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
        }
    }

    fn lower_local(&mut self, local: &Local, out: &mut Vec<execution::Statement>) -> Result<()> {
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

        if let Some(statement) = self.extended_temporaries.len().checked_sub(1) {
            mark_extending(init, statement, &mut self.extended);
            // A binding that borrows what it matches needs the matched value to stay.
            let mut borrows = false;
            local.pattern.for_each_pattern(&mut |pattern| {
                if let PatternKind::NewBinding(binding) = pattern.kind() {
                    borrows |= binding.is_by_ref();
                }
            });
            if borrows {
                mark_extended_operand(init, statement, &mut self.extended);
            }
        }

        // `let ... else` is refutable, so it always needs a `Bind` -- Rust rejects it for a
        // pattern that cannot fail.
        let else_block = match &local.diverge {
            Some(diverge) => {
                ensure!(
                    diverge.kind.is_block(),
                    ErrorLevel::Detailed,
                    "diverge is not block"
                );
                let mut else_out = Vec::new();
                diverge.lower_into(self, None, &mut else_out)?;
                Some(execution::Block::new(
                    else_out,
                    vec![],
                    diverge.span.clone(),
                ))
            }
            None => None,
        };

        // A single binding is the common case and deserves the direct form: `x = ..` rather
        // than a temporary plus a destructuring bind.
        if else_block.is_none()
            && let PatternKind::NewBinding(binding) = local.pattern.kind()
            && !binding.is_by_ref()
        {
            if let Some(type_) = &local.type_ascription {
                self.ascribe(Some(binding.local_id().clone()), type_, &local.span);
            }
            let place = Place::local(binding.local_id().clone());
            return init.lower_into(self, Some(&place), out);
        }
        let source = init.lower_operand(self, out)?;
        if let Some(type_) = &local.type_ascription {
            // The type is that of the value the pattern takes apart. If that value is in
            // a place of its own, the type is the place's. A place the source names has
            // a type already.
            let is_own =
                source.place.projections.is_empty() && self.generated.contains(&source.place.local);
            let local_id = is_own.then(|| source.place.local.clone());
            self.ascribe(local_id, type_, &local.span);
        }
        let pattern = local.pattern.lower(self, out)?;
        out.push(execution::Statement::Bind {
            pattern: Box::new(pattern),
            source,
            else_block,
        });
        Ok(())
    }

    pub fn definitions(&self) -> Definitions<'a> {
        self.definitions
    }
}

/// Mark the temporaries a `let` extends, given its initializer `expression`.
///
/// A temporary normally lasts until the end of its statement. One that the variable of a
/// `let` would still point at after that -- `let r = &make();` -- lasts as long as the
/// variable instead. Which ones those are is decided by the form of the initializer alone:
/// the operand of a `&` that is the initializer itself, or is an element of a tuple, array or
/// struct literal, the operand of a cast, or the value of a block that is.
///
/// Not covered: the base of an index expression, and the arguments of a tuple struct or
/// variant constructor.
fn mark_extending(
    expression: &Expression,
    statement: usize,
    extended: &mut HashMap<*const Expression, usize>,
) {
    let mut mark = |expression: &Expression| mark_extending(expression, statement, extended);
    match &expression.kind {
        ExpressionKind::Reference(reference) => {
            mark_extended_operand(&reference.base, statement, extended);
            mark_extending(&reference.base, statement, extended);
        }
        ExpressionKind::Tuple(tuple) => tuple.fields.iter().for_each(mark),
        ExpressionKind::Array(array) => array.elements.iter().for_each(mark),
        ExpressionKind::StructOrVariant(literal) => {
            literal.fields.iter().for_each(|field| mark(&field.value))
        }
        ExpressionKind::Cast(cast) => mark(&cast.base),
        ExpressionKind::Unsize(unsize) => mark(&unsize.base),
        ExpressionKind::Group(group) => mark(&group.inner),
        ExpressionKind::Parenthesized(parenthesized) => mark(&parenthesized.inner),
        ExpressionKind::Block(block) => {
            if let Some(Statement::Expr(value, None)) = block.block.statements.last() {
                mark(value);
            }
        }
        _ => {}
    }
}

/// Mark `expression` as one whose value has to outlive the `let` it is in, and with it
/// whatever that value is a part of or is reached through.
fn mark_extended_operand(
    expression: &Expression,
    statement: usize,
    extended: &mut HashMap<*const Expression, usize>,
) {
    extended.insert(expression as *const Expression, statement);
    let inner = match &expression.kind {
        ExpressionKind::FieldAccess(access) => &access.base,
        ExpressionKind::Unary(unary) => &unary.base,
        ExpressionKind::Unsize(unsize) => &unsize.base,
        ExpressionKind::Group(group) => &group.inner,
        ExpressionKind::Parenthesized(parenthesized) => &parenthesized.inner,
        _ => return,
    };
    mark_extended_operand(inner, statement, extended);
}

fn collect_bindings(pattern: &Pattern, out: &mut Vec<LocalId>) {
    pattern.for_each_binding(&mut |ident| {
        out.push(ident.clone());
    });
}

impl FunctionBody {
    /// Lower this body to the representation execution runs on.
    ///
    /// Arguments become [`execution::Body::arguments`] rather than statements, and the
    /// return local becomes the body's return place -- so `return x` and the trailing
    /// expression both resolve to an assignment to it.
    pub fn lower(&self, context: Definitions<'_>) -> Result<execution::Body> {
        let mut ctx = LoweringContext::new(
            context,
            self.locals().clone(),
            self.return_type().clone(),
            self.syn_repr().return_type_span().clone().into_owned(),
        );

        // The resolver prepends one `Local` per argument, in declaration order. An argument
        // bound by a pattern is received into a local of its own and destructured from it,
        // like `fn f(_arg: T) { let PAT = _arg; .. }`.
        let mut arguments = Vec::new();
        let mut prologue = Vec::new();
        // Each argument is declared before the bindings of its pattern, so that it is
        // dropped after them.
        let mut declared = Vec::new();
        let mut argument_count = 0;
        ctx.push_temp_scope();
        for statement in &self.block().statements {
            let Statement::Local(local) = statement else {
                break;
            };
            if !matches!(local.init_value, Some(LocalInitValue::Argument(_))) {
                break;
            }
            argument_count += 1;
            // The types of the arguments of a function are in its signature. Those of a
            // closure are only here, where its first argument is the closure itself.
            let written = if self.signature().is_none() && argument_count > 1 {
                local.type_ascription.as_ref()
            } else {
                None
            };
            if let PatternKind::NewBinding(binding) = local.pattern.kind()
                && !binding.is_by_ref()
            {
                if let Some(written) = written {
                    ctx.ascribe(Some(binding.local_id().clone()), written, &local.span);
                }
                arguments.push(binding.local_id().clone());
                declared.push(binding.local_id().clone());
                continue;
            }
            let type_ = local.pattern.type_.clone();
            let argument = ctx.new_argument(local.span.clone(), type_.clone());
            if let Some(written) = written {
                ctx.ascribe(Some(argument.clone()), written, &local.span);
            }
            arguments.push(argument.clone());
            declared.push(argument.clone());
            let pattern = local.pattern.lower(&mut ctx, &mut prologue)?;
            prologue.push(execution::Statement::Bind {
                pattern: Box::new(pattern),
                source: execution::Operand::new(
                    Place::local(argument),
                    local.span.clone(),
                    type_,
                    context,
                ),
                else_block: None,
            });
            collect_bindings(&local.pattern, &mut declared);
        }
        let temporaries = ctx.pop_temp_scope()?;
        if !temporaries.is_empty() {
            prologue = vec![execution::Statement::TemporaryFrame {
                statements: prologue,
                temporaries,
                scope_end: self.block().close_brace.clone(),
            }];
        }

        let return_place = ctx.return_place().clone();
        if self.signature().is_none() {
            // As for the arguments: what a closure returns is only written here.
            let span = self.syn_repr().return_type_span().into_owned();
            ctx.ascribe(Some(return_place.local.clone()), self.return_type(), &span);
        }
        let block = ctx.lower_statements(
            &self.block().statements[argument_count..],
            Some(&return_place),
            prologue,
            declared,
            self.block().close_brace.clone(),
        )?;
        ctx.ensure_balanced()?;
        let return_local = ctx.return_local.clone();
        let ascriptions = ctx.take_ascriptions();
        let (locals, generated) = ctx.into_locals();
        let flags = collect_init_flags(&block, &locals, self.knowns(), context)?;
        let body = execution::Body::new(
            self.syn_repr().primary_span().into_owned(),
            self.syn_repr().ident().cloned(),
            locals,
            arguments,
            return_local,
            block,
            flags,
            self.knowns().clone(),
            context,
        )?
        .with_generated_locals(generated);
        let declared = match self.signature() {
            Some(signature) => Declared::Function(signature),
            None => Declared::Nothing,
        };
        let requirements = check_body(
            &body,
            self.scope_path(),
            self.knowns(),
            declared,
            &ascriptions,
            context,
        )?;
        Ok(body.with_closure_requirements(requirements))
    }
}

impl ConstBody {
    /// Lower this const to the representation execution runs on.
    ///
    /// A const is a body with no arguments whose whole content is one expression, assigned
    /// to the return place. Temporaries the expression needs are dropped after it, like any
    /// other statement's.
    pub fn lower(&self, context: Definitions<'_>) -> Result<execution::Body> {
        let mut ctx = LoweringContext::new(
            context,
            self.locals().clone(),
            self.expression().type_().clone(),
            self.syn_repr().primary_span().into_owned(),
        );
        let return_place = ctx.return_place().clone();

        let mut statements = Vec::new();
        ctx.push_temp_scope();
        let result = self
            .expression()
            .lower_into(&mut ctx, Some(&return_place), &mut statements);
        let temporaries = ctx.pop_temp_scope()?;
        result?;
        ctx.ensure_balanced()?;
        let return_local = ctx.return_local.clone();
        let ascriptions = ctx.take_ascriptions();
        let (locals, generated) = ctx.into_locals();
        let block = execution::Block::new(statements, temporaries, self.expression().span.clone());
        let flags = collect_init_flags(&block, &locals, self.knowns(), context)?;
        let body = execution::Body::new(
            self.syn_repr().primary_span().into_owned(),
            self.syn_repr().ident().cloned(),
            locals,
            Vec::new(),
            return_local,
            block,
            flags,
            self.knowns().clone(),
            context,
        )?
        .with_generated_locals(generated);
        check_body(
            &body,
            self.scope_path(),
            self.knowns(),
            Declared::Const,
            &ascriptions,
            context,
        )?;
        Ok(body)
    }
}
