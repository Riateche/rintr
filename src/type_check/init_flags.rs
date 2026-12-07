//! Deciding which places a body has to track the initialization of.
//!
//! Most values are initialized once and dropped once, so they only need one flag: the local
//! itself. What needs more is a value that gets taken apart -- a field moved away while its
//! siblings stay. Such a field gets a flag of its own, and the flag of the place enclosing it
//! comes to mean "the rest of it".
//!
//! Assignment creates no flag. Rust has no way to build a struct, variant or tuple field by
//! field, so a field can only be written into a value that is already there, and writing it
//! changes nothing about how much of that value is initialized. Execution enforces that with
//! [`CallFrame::ensure_place_writable`](crate::execution::CallFrame::ensure_place_writable).
//!
//! What this pass does reject is a move that leaves a `Drop` implementation nothing to run on:
//! `Drop::drop` takes `&mut self` and so needs all of `self`.

use {
    crate::{
        bail,
        definitions::Knowns,
        error::{Error, ErrorId, ErrorLevel, Result},
        execution::{
            Arm, Block, Callee, InitFlags, InitFlagsBuilder, Operand, Place, Projection, Rvalue,
            Statement, find_drop_impl, type_of_place,
        },
        packages::Definitions,
        type_::Type,
        type_check::{LocalId, Pattern},
    },
    indexmap::IndexMap,
    proc_macro2::Span,
};

/// Build the initialization flags of one lowered body.
///
/// `knowns` are the bounds the body was written under, and are the only thing that can say a
/// generic type is `Copy`: without a `T: Copy` bound, a `T` is treated as something that moves.
pub fn collect_init_flags(
    block: &Block,
    locals: &IndexMap<LocalId, Type>,
    knowns: &Knowns,
    context: Definitions<'_>,
) -> Result<InitFlags> {
    let mut collector = Collector::default();
    for local in locals.keys() {
        collector.builder.insert(&Place::local(local.clone()));
    }
    collector.visit_block(block);
    collector.check_drop_impls(locals, knowns, context)?;
    Ok(collector.builder.finish())
}

#[derive(Default)]
struct Collector {
    builder: InitFlagsBuilder,
    /// Projected places read in a position that may move out of them, with what lives there.
    moves: Vec<(Place, Type, Span)>,
}

impl Collector {
    /// Register a place being read somewhere that may take the value away.
    ///
    /// Only a read of a field path itself can take a field out of what encloses it: reading
    /// `(*p.a)` reaches through a reference, and what it may move lives in whichever frame owns
    /// the referent, not in `p`.
    fn read(&mut self, place: &Place, type_: &Type, span: &Span) {
        let path = place.flag_path();
        if path.projections.is_empty() || path.projections.len() != place.projections.len() {
            return;
        }
        self.builder.insert(&path);
        self.moves.push((path, type_.clone(), span.clone()));
    }

    fn read_operand(&mut self, operand: &Operand) {
        self.read(&operand.place, &operand.type_, &operand.span);
    }

    /// Register the places a pattern takes out of the value it matches.
    fn bind(&mut self, pattern: &Pattern, source: &Operand) {
        let mut consumed = Vec::new();
        pattern.for_each_consumed_place(&source.place, &mut |place, type_| {
            consumed.push((place.clone(), type_.clone()));
        });
        for (place, type_) in consumed {
            self.read(&place, &type_, &source.span);
        }
    }

    fn visit_block(&mut self, block: &Block) {
        for statement in &block.statements {
            self.visit_statement(statement);
        }
    }

    fn visit_statement(&mut self, statement: &Statement) {
        match statement {
            // The destination needs no flag: see the module comment.
            Statement::Assign { value, .. } => self.visit_rvalue(value),
            Statement::Bind {
                pattern,
                source,
                else_block,
            } => {
                self.read_operand(source);
                self.bind(pattern, source);
                if let Some(else_block) = else_block {
                    self.visit_block(else_block);
                }
            }
            Statement::If {
                condition,
                then_block,
                else_block,
            } => {
                self.read_operand(condition);
                self.visit_block(then_block);
                if let Some(else_block) = else_block {
                    self.visit_block(else_block);
                }
            }
            Statement::Loop { body, .. } | Statement::LabeledBlock { body, .. } => {
                self.visit_block(body)
            }
            Statement::Match { scrutinee, arms } => {
                self.read_operand(scrutinee);
                for Arm {
                    pattern,
                    guard,
                    body,
                } in arms
                {
                    self.bind(pattern, scrutinee);
                    if let Some(guard) = guard {
                        self.visit_block(&guard.block);
                        self.read_operand(&guard.condition);
                    }
                    self.visit_block(body);
                }
            }
            Statement::Ascribe { .. }
            | Statement::Break { .. }
            | Statement::Continue { .. }
            | Statement::Return { .. } => {}
            Statement::TemporaryFrame { statements, .. } => {
                for statement in statements {
                    self.visit_statement(statement);
                }
            }
        }
    }

    fn visit_rvalue(&mut self, value: &Rvalue) {
        match value {
            Rvalue::Place(operand)
            | Rvalue::Cast { operand, .. }
            | Rvalue::Repeat { operand, .. } => self.read_operand(operand),
            // Borrowing reads the address, not the value: nothing moves.
            Rvalue::Ref { .. } => {}
            Rvalue::Call {
                callee, arguments, ..
            } => {
                if let Callee::Place(operand) = callee {
                    self.read_operand(operand);
                }
                for argument in arguments {
                    self.read_operand(argument);
                }
            }
            Rvalue::Aggregate { operands, .. } => {
                for operand in operands {
                    self.read_operand(operand);
                }
            }
            Rvalue::Literal(_)
            | Rvalue::ConstParameterValue(_)
            | Rvalue::FunctionPointer(_)
            | Rvalue::Const(_)
            | Rvalue::StaticAddress(_)
            | Rvalue::ConstAddress(_) => {}
        }
    }

    /// Reject a move that would leave a `Drop` implementation with an incomplete `self`.
    fn check_drop_impls(
        &self,
        locals: &IndexMap<LocalId, Type>,
        knowns: &Knowns,
        context: Definitions<'_>,
    ) -> Result<()> {
        for (place, type_, span) in &self.moves {
            // Reading a `Copy` field copies it; the value it came out of stays whole. A generic
            // type is only `Copy` if the body's own bounds say so -- otherwise it is treated as
            // something that moves.
            if context.is_copy(type_, knowns) {
                continue;
            }
            self.check_ancestors(locals, place, knowns, context, span)?;
        }
        Ok(())
    }

    /// Complain about an enclosing value that implements `Drop`.
    fn check_ancestors(
        &self,
        locals: &IndexMap<LocalId, Type>,
        place: &Place,
        knowns: &Knowns,
        context: Definitions<'_>,
        span: &Span,
    ) -> Result<()> {
        let mut child = place.clone();
        while let Some(current) = child.parent() {
            // Even if the content of the box is moved out, its `Drop` impl still runs --
            // it only frees the allocation.
            if child.projections.last() == Some(&Projection::BoxDeref) {
                break;
            }
            // A place inside an enum has no static type; the enum itself, further up, does.
            if let Some(type_) = type_of_place(locals, &current, context)?
                && find_drop_impl(context, &type_, knowns, ErrorLevel::Detailed).is_some()
            {
                bail!(Error::new(
                    ErrorId::MoveOutOfTypeImplementingDrop,
                    span,
                    format!(
                        "cannot partially move out of {} that implements `Drop`",
                        type_.description_for_error()
                    ),
                    "partially uninitialized",
                    ErrorLevel::Detailed,
                ));
            }
            child = current;
        }
        Ok(())
    }
}
