//! Lowering expressions. See [`crate::analysis::lower`] for the rules this follows.

use {
    super::{
        Expression, ExpressionKind,
        array::ArrayExpression,
        assign::AssignExpression,
        binary::BinaryExpression,
        block::BlockExpression,
        break_::BreakExpression,
        call::CallExpression,
        cast::CastExpression,
        condition::Subcondition,
        field_access::{FieldAccessExpression, FieldAccessKind},
        for_loop::ForLoopExpression,
        if_::IfExpression,
        loop_::LoopExpression,
        match_::MatchExpression,
        range::{RangeExpression, field_member},
        reference::ReferenceExpression,
        repeat::RepeatExpression,
        return_::ReturnExpression,
        struct_or_variant::StructOrVariantExpression,
        tuple::TupleExpression,
        unary::UnaryExpression,
        unsize::UnsizeExpression,
        while_loop::WhileLoopExpression,
    },
    crate::{
        bail,
        definitions::{FunctionDefinition, Knowns, StructVariantOrUnionDefinition},
        error::{Context, Error, ErrorId, ErrorLevel, Result},
        execution::{
            self, AggregateKind, BorrowKind, Callee, Guard, Operand, Place, Projection, Rvalue,
            Statement,
        },
        infer::has_regions,
        type_::{PointerType, RefType, Type},
        type_check::{
            Label, LocalId, Pattern, expression::match_::MatchArm, lower::LoweringContext,
        },
        vtable::vtable_layout,
        well_known::WELL_KNOWN,
    },
    itertools::Itertools,
    proc_macro2::Span,
    std::iter::once,
    syn::Ident,
};

type Out = Vec<execution::Statement>;

/// Where an expression's value should go.
///
/// The distinction that matters is between "I have a place for it" and "produce it wherever
/// you like" -- only the latter lets a place expression avoid a pointless copy -- and between
/// both of those and "nobody wants it", which is what keeps `if c { .. }` in statement
/// position from allocating a unit temporary.
#[derive(Debug, Clone, Copy)]
pub enum Destination<'a> {
    Into(&'a Place),
    Anywhere,
    Discard,
}

impl Destination<'_> {
    /// A place to write into, allocating a temporary if the caller did not name one.
    fn place(self, ctx: &mut LoweringContext, span: &Span, type_: &Type) -> Option<Place> {
        match self {
            Destination::Into(place) => Some(place.clone()),
            Destination::Anywhere => Some(Place::local(ctx.new_temp(span.clone(), type_.clone()))),
            Destination::Discard => None,
        }
    }
}

/// What lowering an expression turned out to produce.
///
/// One classification, decided by the same match that does the lowering -- rather than a
/// separate `is_place` predicate that the lowering has to agree with.
#[derive(Debug)]
pub enum Lowered {
    /// Memory that already exists: a local, or a projection from one. Reading it is free and
    /// writing through it is what makes assignment and `&mut` work.
    Place(Place),
    /// A computation the caller has to store somewhere.
    Value(Rvalue),
    /// The expression emitted its own statements, writing the given place if it produced a
    /// value. Control flow that assigns from several branches works this way.
    Written(Option<Place>),
    /// Transfers control; no value is ever produced.
    Diverges,
}

impl Expression {
    /// Lower this expression, emitting whatever statements it needs into `out`.
    ///
    /// `destination` only matters to the kinds that write it themselves -- control flow
    /// assigning from several branches. Everything else reports what it is and lets the
    /// caller decide where it goes.
    pub fn lower(
        &self,
        ctx: &mut LoweringContext,
        destination: Destination<'_>,
        out: &mut Out,
    ) -> Result<Lowered> {
        let span = self.span.clone();
        match &self.kind {
            // Places: memory that already exists.
            ExpressionKind::LocalBindingValue(expression) => {
                Ok(Lowered::Place(Place::local(expression.local_id.clone())))
            }
            ExpressionKind::Group(expression) => expression.inner.lower(ctx, destination, out),
            ExpressionKind::Parenthesized(expression) => {
                expression.inner.lower(ctx, destination, out)
            }
            // A static's memory is not a local, so it is reached
            // through a pointer to it. Unlike a const, which is copied into a fresh value,
            // this keeps reads, writes and borrows on the static's own memory.
            ExpressionKind::Static(expression) => {
                let pointer_type = PointerType::new(
                    expression.definition.type_().clone(),
                    expression.definition.is_mutable(),
                );
                let pointer = Place::local(ctx.new_temp(span.clone(), pointer_type.into()));
                out.push(execution::Statement::Assign {
                    place: pointer.clone(),
                    value: Rvalue::StaticAddress(expression.definition.clone()),
                    span,
                });
                Ok(Lowered::Place(pointer.project(Projection::Deref)))
            }
            ExpressionKind::FieldAccess(expression) => expression.lower(ctx, out),
            ExpressionKind::Unary(expression) => expression.lower(ctx, out),
            ExpressionKind::Unsize(expression) => expression.lower(ctx, out),

            // Control flow, which writes its own destination.
            ExpressionKind::If(expression) => expression.lower(ctx, destination, out),
            ExpressionKind::Match(expression) => expression.lower(ctx, destination, out),
            ExpressionKind::Block(expression) => {
                expression.lower(ctx, destination, &span, &self.type_, out)
            }
            ExpressionKind::Loop(expression) => {
                expression.lower(ctx, destination, &span, &self.type_, out)
            }
            ExpressionKind::WhileLoop(expression) => expression.lower(ctx, out),
            ExpressionKind::ForLoop(expression) => expression.lower(ctx, out),
            ExpressionKind::Assign(expression) => expression.lower(ctx, out),
            ExpressionKind::Binary(expression) => expression.lower(ctx, destination, out),
            ExpressionKind::Break(expression) => expression.lower(ctx, out),
            ExpressionKind::Return(expression) => expression.lower(ctx, out),
            ExpressionKind::Continue(expression) => {
                let label: Option<Label> = expression.label.clone().map(Into::into);
                ctx.check_continue(label.as_ref(), &expression.span, ErrorLevel::Detailed)?;
                out.push(execution::Statement::Continue {
                    label,
                    span: expression.span.clone(),
                });
                Ok(Lowered::Diverges)
            }

            // Values the caller has to store.
            ExpressionKind::Literal(expression) => Ok(Lowered::Value(Rvalue::Literal(
                expression.literal.syn_repr.clone(),
            ))),
            ExpressionKind::FunctionPointer(expression) => Ok(Lowered::Value(
                Rvalue::FunctionPointer(expression.definition.clone()),
            )),
            ExpressionKind::Const(expression) => {
                Ok(Lowered::Value(Rvalue::Const(expression.definition.clone())))
            }
            ExpressionKind::ConstParameter(expression) => Ok(Lowered::Value(
                Rvalue::ConstParameterValue(expression.value.clone()),
            )),
            ExpressionKind::UnitStructOrVariantValue(expression) => {
                Ok(Lowered::Value(Rvalue::Aggregate {
                    type_: self.type_.clone(),
                    memory_layout: self.type_.try_memory_layout(ctx.definitions())?,
                    kind: AggregateKind::StructOrVariant(expression.definition.clone()),
                    variant_index: expression.definition.as_variant().map(|v| v.index()),
                    operands: Vec::new(),
                }))
            }
            ExpressionKind::Call(expression) => expression.lower(ctx, out),
            ExpressionKind::Cast(expression) => expression.lower(ctx, out),
            ExpressionKind::Reference(expression) => expression.lower(ctx, out),
            ExpressionKind::Tuple(expression) => expression.lower(ctx, &self.type_, out),
            ExpressionKind::Array(expression) => expression.lower(ctx, &self.type_, out),
            ExpressionKind::Repeat(expression) => expression.lower(ctx, out),
            ExpressionKind::StructOrVariant(expression) => expression.lower(ctx, &self.type_, out),
            ExpressionKind::Range(expression) => expression.lower(ctx, &self.type_, out),

            // Sugar analysis should have promoted, and constructs not supported yet.
            ExpressionKind::MethodCall(_) => bail!(Error::new(
                ErrorId::Internal,
                &span,
                "method call was not resolved during analysis",
                "unresolved method call",
                ErrorLevel::Detailed,
            )),
            ExpressionKind::Index(_) => bail!(Error::new(
                ErrorId::Internal,
                &span,
                "index expression was not resolved during analysis",
                "unresolved index",
                ErrorLevel::Detailed,
            )),
            ExpressionKind::Closure(_) => bail!(Error::new(
                ErrorId::Internal,
                &span,
                "closure constructor was not promoted during analysis",
                "unresolved closure",
                ErrorLevel::Detailed,
            )),
        }
    }

    /// Emit statements that execute this expression and that
    /// leave the expression's value in `destination`, or that simply
    /// run it when there is no destination.
    pub fn lower_into(
        &self,
        ctx: &mut LoweringContext,
        destination: Option<&Place>,
        out: &mut Out,
    ) -> Result<()> {
        let span = self.span.clone();
        let lowered = self.lower(
            ctx,
            match destination {
                Some(destination) => Destination::Into(destination),
                None => Destination::Discard,
            },
            out,
        )?;
        match lowered {
            Lowered::Place(source) => {
                // Reading a place has no effect, so with nowhere to put it there is nothing
                // to do.
                if let Some(destination) = destination {
                    out.push(execution::Statement::Assign {
                        place: destination.clone(),
                        value: Rvalue::Place(Operand::new(
                            source,
                            span.clone(),
                            self.type_().clone(),
                            ctx.definitions(),
                        )),
                        span,
                    });
                }
            }
            Lowered::Value(value) => {
                // A computation still has to write somewhere even when its value is
                // discarded -- `f();` runs the call.
                let place = match destination {
                    Some(destination) => destination.clone(),
                    None => Place::local(ctx.new_temp(span.clone(), self.type_.clone())),
                };
                out.push(execution::Statement::Assign { place, value, span });
            }
            Lowered::Written(_) | Lowered::Diverges => {}
        }
        Ok(())
    }

    /// Emit statements to execute this expression and make the output value available at a
    /// place, paired with the span it came from.
    ///
    /// If the expression isn't a place expression, this function introduces a temporary
    /// binding and assignment. The span travels with the place so that an error about the
    /// value points at the source that produced it, not at the statement consuming it.
    pub fn lower_operand(&self, ctx: &mut LoweringContext, out: &mut Out) -> Result<Operand> {
        let span = self.span.clone();
        // What would be a temporary here has to be kept for good: see `ConstBody::lower`.
        if ctx.is_extended_by_initializer(self)? {
            let place = ctx.hoist(self, true, out)?;
            return Ok(Operand::new(
                place,
                span,
                self.type_().clone(),
                ctx.definitions(),
            ));
        }
        let place = match self.lower(ctx, Destination::Anywhere, out)? {
            Lowered::Place(place) => place,
            Lowered::Value(value) => {
                let place = Place::local(ctx.new_temp(span.clone(), self.type_.clone()));
                out.push(execution::Statement::Assign {
                    place: place.clone(),
                    value,
                    span: span.clone(),
                });
                place
            }
            Lowered::Written(Some(place)) => place,
            // `Anywhere` always yields a place, so this is a diverging operand such as
            // `f(return 1)`. Nothing will read it.
            Lowered::Written(None) | Lowered::Diverges => {
                Place::local(ctx.new_temp(span.clone(), self.type_.clone()))
            }
        };
        if place.projections.is_empty() {
            ctx.extend_temporary(self, &place.local);
        }
        Ok(Operand::new(
            place,
            span,
            self.type_().clone(),
            ctx.definitions(),
        ))
    }

    /// Returns `Place` representation of this expression, or an error if it's not
    /// a place expression.
    pub fn lower_place(&self, ctx: &mut LoweringContext, out: &mut Out) -> Result<Place> {
        match self.lower(ctx, Destination::Anywhere, out)? {
            Lowered::Place(place) => Ok(place),
            other => bail!(Error::new(
                ErrorId::Internal,
                &self.span,
                format!(
                    "expected a place expression, got {other:?} for {:?}",
                    self.span
                ),
                "not a place",
                ErrorLevel::Detailed
            )),
        }
    }
}

fn lower_operands(
    expressions: &[Expression],
    ctx: &mut LoweringContext,
    out: &mut Out,
) -> Result<Vec<Operand>> {
    expressions
        .iter()
        .map(|expression| expression.lower_operand(ctx, out))
        .collect()
}

impl FieldAccessExpression {
    /// A field of a place is a place: `x.a` names part of `x` rather than copying it.
    fn lower(&self, ctx: &mut LoweringContext, out: &mut Out) -> Result<Lowered> {
        let base = self.base.lower_operand(ctx, out)?;
        let kind = self.kind.as_ref().ok_or_else(|| {
            crate::Error::new(
                crate::ErrorId::Internal,
                &self.span,
                "field access was not resolved during analysis",
                "unresolved field",
                ErrorLevel::Detailed,
            )
        })?;
        let member = &self.member;
        // Resolve the name to a position once, here, rather than on every access at run time.
        let index = match kind {
            FieldAccessKind::Struct(definition) => definition.fields().field_index(member)?,
            FieldAccessKind::Union(definition) => definition.fields().field_index(member)?,
            FieldAccessKind::Tuple(type_) => type_.field_index(member)?,
        };
        Ok(Lowered::Place(base.place.project(match member {
            syn::Member::Named(ident) => Projection::named_field(index, ident.clone()),
            syn::Member::Unnamed(_) => Projection::unnamed_field(index),
        })))
    }
}

impl UnsizeExpression {
    /// An array seen as a slice is the same place: nothing to compute, nothing to write.
    /// The length only becomes a value when a reference is taken, which `Rvalue::Ref` does
    /// from the destination type.
    fn lower(&self, ctx: &mut LoweringContext, out: &mut Out) -> Result<Lowered> {
        Ok(Lowered::Place(self.base.lower_operand(ctx, out)?.place))
    }
}

impl UnaryExpression {
    /// Only `*` survives analysis; `!` and `-` are promoted to trait calls.
    fn lower(&self, ctx: &mut LoweringContext, out: &mut Out) -> Result<Lowered> {
        let syn::UnOp::Deref(_) = self.op else {
            bail!(
                ErrorLevel::Detailed,
                "unary operator was not promoted to a call during analysis: {:?}",
                self.op
            );
        };
        // Whatever produced the pointer, the pointee is owned elsewhere -- so this is a
        // place, and writing through it writes the pointee. A box is the exception: it owns
        // its pointee, which is what lets `*b` be moved out of.
        let projection = if self.base.type_.box_target().is_some() {
            Projection::BoxDeref
        } else {
            Projection::Deref
        };
        let base = self.base.lower_operand(ctx, out)?;
        Ok(Lowered::Place(base.place.project(projection)))
    }
}

impl BlockExpression {
    fn lower(
        &self,
        ctx: &mut LoweringContext,
        destination: Destination<'_>,
        span: &Span,
        type_: &Type,
        out: &mut Out,
    ) -> Result<Lowered> {
        let place = destination.place(ctx, span, type_);
        // A block that ends in a statement is `()`, unless it never gets to its end.
        let has_tail = matches!(
            self.block.statements.last(),
            Some(crate::type_check::statement::Statement::Expr(_, None))
        );
        if !has_tail && type_ == &Type::UNIT {
            write_unit(ctx, place.as_ref(), span, out)?;
        }
        if let Some(label) = &self.label {
            return self.lower_labeled(ctx, label.clone().into(), place, out);
        }
        // A nested block needs no statement of its own: `lower_block` already positions its
        // drops at its end, so inlining the statements keeps them there.
        let block = ctx.lower_block(&self.block, place.as_ref())?;
        if block.temporaries.is_empty() {
            out.extend(block.statements);
        } else {
            out.push(Statement::TemporaryFrame {
                statements: block.statements,
                temporaries: block.temporaries,
                scope_end: block.scope_end,
            });
        }
        Ok(Lowered::Written(place))
    }

    /// A labeled block keeps a statement of its own, unlike an unlabeled one: `break 'a x`
    /// writes to the block's output and jumps, and the jump needs a construct to land
    /// after. Its body needs no `TemporaryFrame` either -- a block drops its temporaries
    /// whichever way control leaves it.
    fn lower_labeled(
        &self,
        ctx: &mut LoweringContext,
        label: Label,
        place: Option<Place>,
        out: &mut Out,
    ) -> Result<Lowered> {
        ctx.push_labeled_block(label.clone(), place.clone());
        let body = ctx.lower_block(&self.block, place.as_ref());
        ctx.pop_jump_frame()?;
        out.push(Statement::LabeledBlock { label, body: body? });
        Ok(Lowered::Written(place))
    }
}

impl LoopExpression {
    fn lower(
        &self,
        ctx: &mut LoweringContext,
        destination: Destination<'_>,
        span: &Span,
        type_: &Type,
        out: &mut Out,
    ) -> Result<Lowered> {
        let label: Option<Label> = self.label.clone().map(Into::into);
        // A `loop` produces a value only through `break x`, so the output place has to exist
        // before the body is lowered.
        let place = destination.place(ctx, span, type_);
        ctx.push_loop(label.clone(), place.clone());
        let body = ctx.lower_block(&self.body, None);
        ctx.pop_jump_frame()?;
        out.push(execution::Statement::Loop { label, body: body? });
        Ok(Lowered::Written(place))
    }
}

impl AssignExpression {
    fn lower(&self, ctx: &mut LoweringContext, out: &mut Out) -> Result<Lowered> {
        // The value is evaluated before the place it goes to, as the language says. In
        // `a[i] = a[0]` the left side is a call that borrows `a` as mutable, and the right
        // side has to be done reading `a` by then.
        //
        // Parts of `self.right` may depend on `self.left` (e.g. `x = x + 1`).
        // We want to drop the previous value of the left side before assigning new value.
        // Computing `self.right` into a separate local ensures that dropping previous value
        // of the left side will not invalidate the right side.
        //
        // Note: auto-generated assignments are never self-referential.
        let temp = Place::local(ctx.new_temp(self.right.span.clone(), self.right.type_.clone()));
        self.right.lower_into(ctx, Some(&temp), out)?;
        // The left side must stay a place: writing through a copy of it would be a no-op.
        let place = self.left.lower_place(ctx, out)?;
        out.push(Statement::Assign {
            place,
            value: Rvalue::Place(Operand::new(
                temp,
                self.right.span.clone(),
                self.right.type_.clone(),
                ctx.definitions(),
            )),
            span: self.span.clone(),
        });
        // An assignment's own value is `()`, which is zero-sized.
        Ok(Lowered::Written(None))
    }
}

impl BreakExpression {
    fn lower(&self, ctx: &mut LoweringContext, out: &mut Out) -> Result<Lowered> {
        let label: Option<Label> = self.label.clone().map(Into::into);
        let error_level = ErrorLevel::Detailed;
        match &self.value {
            // `break x` is an assignment to the loop's output, then a plain jump.
            Some(value) => {
                let output = ctx
                    .break_output(label.as_ref(), &self.span, error_level)?
                    .ok_or_else(|| {
                        crate::Error::new(
                            crate::ErrorId::BreakOutsideLoop,
                            &self.span,
                            "this loop cannot produce a value",
                            "unexpected value",
                            ErrorLevel::Detailed,
                        )
                    })?;
                value.lower_into(ctx, Some(&output), out)?;
            }
            // Check the loop exists even when there is no value to place.
            None => {
                ctx.break_output(label.as_ref(), &self.span, error_level)?;
            }
        }
        out.push(execution::Statement::Break {
            label,
            span: self.span.clone(),
        });
        Ok(Lowered::Diverges)
    }
}

impl ReturnExpression {
    fn lower(&self, ctx: &mut LoweringContext, out: &mut Out) -> Result<Lowered> {
        if let Some(value) = &self.value {
            let return_place = ctx.return_place().clone();
            value.lower_into(ctx, Some(&return_place), out)?;
        }
        out.push(execution::Statement::Return {
            span: self.span.clone(),
        });
        Ok(Lowered::Diverges)
    }
}

impl CastExpression {
    fn lower(&self, ctx: &mut LoweringContext, out: &mut Out) -> Result<Lowered> {
        // Action should always be present after successful type check.
        let action = self.action.clone().with_context(ErrorLevel::Detailed, || {
            format!(
                "cast from `{}` to `{}` was never resolved",
                self.base.type_, self.destination_type
            )
        })?;
        // The vtable can be built here when the body is not generic; otherwise the
        // substitution each call site makes is what settles the type being erased.
        let action = action.resolve_vtable(ctx.definitions(), &self.as_span)?;
        let value = Rvalue::Cast {
            operand: self.base.lower_operand(ctx, out)?,
            span: self.as_span.clone(),
            action,
        };
        if !has_regions(&self.destination_type) {
            return Ok(Lowered::Value(value));
        }
        // The type after `as` names a lifetime, which the place the value goes to does not
        // have to have: `x as &'static str` can be kept in a variable that later holds a
        // shorter borrow. So the value is made in a place of exactly the type written, for
        // the borrow checker to see, and goes on from there.
        let local = ctx.new_temp(self.span.clone(), self.destination_type.clone());
        out.push(Statement::Assign {
            place: Place::local(local.clone()),
            value,
            span: self.span.clone(),
        });
        ctx.ascribe(
            Some(local.clone()),
            &self.destination_type,
            &self.destination_type_span,
        );
        Ok(Lowered::Value(Rvalue::Place(Operand::new(
            Place::local(local),
            self.span.clone(),
            self.destination_type.clone(),
            ctx.definitions(),
        ))))
    }
}

impl ReferenceExpression {
    fn lower(&self, ctx: &mut LoweringContext, out: &mut Out) -> Result<Lowered> {
        self.lower_borrow(ctx, true, out)
    }

    /// `may_promote` is false for a borrow that nothing can tell from one of a temporary,
    /// so that it is not worth a const of its own.
    fn lower_borrow(
        &self,
        ctx: &mut LoweringContext,
        may_promote: bool,
        out: &mut Out,
    ) -> Result<Lowered> {
        let kind = match (self.is_raw, self.is_mutable) {
            (true, true) => BorrowKind::RawMut,
            (true, false) => BorrowKind::RawConst,
            (false, true) => BorrowKind::Mut {
                two_phase: self.is_two_phase,
            },
            (false, false) => BorrowKind::Shared,
        };
        let place = if may_promote && ctx.is_promotable(self)? {
            // A constant is kept in memory of its own, where it stays for the rest of the
            // program.
            let place = ctx.hoist(&self.base, self.is_mutable, out)?;
            Operand::new(
                place,
                self.base.span.clone(),
                self.base.type_().clone(),
                ctx.definitions(),
            )
        } else {
            // `&x` refers to `x` itself, but `&make()` has to materialize the value first.
            // The temporary lives to the end of the statement, or as long as the variable
            // of the `let` it initializes.
            self.base.lower_operand(ctx, out)?
        };
        Ok(Lowered::Value(Rvalue::Ref {
            place,
            kind,
            span: self.span.clone(),
        }))
    }
}

impl TupleExpression {
    fn lower(&self, ctx: &mut LoweringContext, self_type: &Type, out: &mut Out) -> Result<Lowered> {
        Ok(Lowered::Value(Rvalue::Aggregate {
            type_: self_type.clone(),
            memory_layout: self_type.try_memory_layout(ctx.definitions())?,
            variant_index: None,
            kind: AggregateKind::Tuple,
            operands: lower_operands(&self.fields, ctx, out)?,
        }))
    }
}

impl RepeatExpression {
    fn lower(&self, ctx: &mut LoweringContext, out: &mut Out) -> Result<Lowered> {
        Ok(Lowered::Value(Rvalue::Repeat {
            operand: self.value.lower_operand(ctx, out)?,
            count: self.length.clone(),
        }))
    }
}

impl ArrayExpression {
    fn lower(&self, ctx: &mut LoweringContext, self_type: &Type, out: &mut Out) -> Result<Lowered> {
        Ok(Lowered::Value(Rvalue::Aggregate {
            kind: AggregateKind::Array,
            type_: self_type.clone(),
            memory_layout: self_type.try_memory_layout(ctx.definitions())?,
            variant_index: None,
            operands: lower_operands(&self.elements, ctx, out)?,
        }))
    }
}

impl CallExpression {
    fn lower(&self, ctx: &mut LoweringContext, out: &mut Out) -> Result<Lowered> {
        // A resolved function pointer names its definition; anything else has to produce a
        // function value first.
        let callee = match &self.callable.kind {
            ExpressionKind::FunctionPointer(callable) => {
                match vtable_slot(&callable.definition, ctx)? {
                    Some(slot) => Callee::VtableSlot {
                        slot,
                        method: callable.definition.clone(),
                    },
                    None => Callee::Function(callable.definition.clone()),
                }
            }
            _ => Callee::Place(self.callable.lower_operand(ctx, out)?),
        };
        let arguments = if self.is_comparison() {
            self.lower_comparison_operands(ctx, out)?
        } else {
            lower_operands(&self.arguments, ctx, out)?
        };
        Ok(Lowered::Value(Rvalue::Call {
            callee,
            arguments,
            span: self.operation_span.clone(),
        }))
    }

    /// Whether this is what `a == b` or `a < b` stands for: a call of a method of
    /// `PartialEq` or `PartialOrd`.
    fn is_comparison(&self) -> bool {
        let ExpressionKind::FunctionPointer(callable) = &self.callable.kind else {
            return false;
        };
        let traits = &WELL_KNOWN.traits;
        callable.definition.trait_instance().is_some_and(|trait_| {
            let path = trait_.trait_().trait_path();
            path == &traits.partial_eq || path == &traits.partial_ord
        })
    }

    /// The operands of a comparison are borrowed for the call and no longer: the methods
    /// cannot return what they are handed, nor keep it. So a constant among them -- the
    /// `0` of `x == 0` -- is left a temporary, which is cheaper than a const of its own
    /// and cannot be told from one.
    fn lower_comparison_operands(
        &self,
        ctx: &mut LoweringContext,
        out: &mut Out,
    ) -> Result<Vec<Operand>> {
        self.arguments
            .iter()
            .map(|argument| {
                let ExpressionKind::Reference(reference) = &argument.kind else {
                    return argument.lower_operand(ctx, out);
                };
                let Lowered::Value(value) = reference.lower_borrow(ctx, false, out)? else {
                    bail!(ErrorLevel::Detailed, "a borrow was not lowered to a value");
                };
                let place =
                    Place::local(ctx.new_temp(argument.span.clone(), argument.type_.clone()));
                out.push(execution::Statement::Assign {
                    place: place.clone(),
                    value,
                    span: argument.span.clone(),
                });
                Ok(Operand::new(
                    place,
                    argument.span.clone(),
                    argument.type_().clone(),
                    ctx.definitions(),
                ))
            })
            .collect()
    }
}

/// The vtable slot a call reaches, for a method whose `Self` is a trait object.
///
/// Analysis only resolves a call to a trait item with a trait object `Self`
/// when the receiver is a trait object.
fn vtable_slot(
    definition: &FunctionDefinition,
    ctx: &mut LoweringContext,
) -> Result<Option<usize>> {
    let (Some(Type::Dyn(dyn_)), Some(trait_)) =
        (definition.self_type(), definition.trait_instance())
    else {
        return Ok(None);
    };
    let layout = vtable_layout(
        dyn_,
        ctx.definitions(),
        &Knowns::EMPTY,
        ErrorLevel::Detailed,
    )?;
    // A method with no slot cannot be reached through a trait object, and method search does
    // not offer one -- so arriving here with `None` means the two disagree.
    let slot = layout
        .slot(trait_.trait_().trait_path(), definition.ident())
        .with_context(ErrorLevel::Detailed, || {
            format!(
                "`{dyn_}` has no vtable slot for method `{}`",
                definition.ident()
            )
        })?;
    Ok(Some(slot))
}

impl BinaryExpression {
    /// `a && b` is `a; if a { b }`, and `a || b` is `a; if a {} else { b }`. There is no `!`
    /// to negate with, so the branches swap instead.
    ///
    /// Each operand is a terminating scope: its temporaries are dropped as soon as it has
    /// been evaluated, the left one's before the right one runs.
    fn lower(
        &self,
        ctx: &mut LoweringContext,
        destination: Destination<'_>,
        out: &mut Out,
    ) -> Result<Lowered> {
        let is_and = match &self.op {
            syn::BinOp::And(_) => true,
            syn::BinOp::Or(_) => false,
            op => bail!(
                ErrorLevel::Detailed,
                "binary operator was not promoted to a call during analysis: {op:?}"
            ),
        };
        let span = self.span.clone();
        // Both sides write the same place, so the result is whichever side decided it. The
        // value is always used -- it is what the `if` tests -- so `Discard` still needs one.
        let place = match destination.place(ctx, &span, &Type::BOOL) {
            Some(place) => place,
            None => Place::local(ctx.new_temp(span.clone(), Type::BOOL)),
        };
        lower_terminating_into(ctx, &self.left, &place, out)?;

        let mut right_out = Vec::new();
        lower_terminating_into(ctx, &self.right, &place, &mut right_out)?;
        let right = execution::Block::new(right_out, vec![], self.right.span.clone());

        let (then_block, else_block) = if is_and {
            (right, None)
        } else {
            (execution::Block::empty(span.clone()), Some(right))
        };
        out.push(execution::Statement::If {
            condition: Operand::new(place.clone(), span, Type::BOOL, ctx.definitions()),
            then_block,
            else_block,
        });
        Ok(Lowered::Written(Some(place)))
    }
}

/// Lower a condition whose temporaries die as soon as it has been evaluated, rather than
/// at the end of the enclosing statement.
///
/// The exception is the temporary holding the condition's own value, which the `if` testing
/// it still has to read: that one moves out to the enclosing scope.
fn lower_terminating_condition(
    ctx: &mut LoweringContext,
    condition: &Expression,
    out: &mut Out,
) -> Result<Operand> {
    ctx.push_temp_scope();
    let mut statements = Vec::new();
    let operand = condition.lower_operand(ctx, &mut statements);
    let mut temporaries = ctx.pop_temp_scope()?;
    let operand = operand?;
    if operand.place.projections.is_empty()
        && let Some(index) = temporaries.iter().position(|t| t == &operand.place.local)
    {
        ctx.adopt_temp(temporaries.remove(index));
    }
    push_frame(out, statements, temporaries, condition.span.clone());
    Ok(operand)
}

/// Lower `expression` into `place`, dropping the temporaries it needed right afterwards.
fn lower_terminating_into(
    ctx: &mut LoweringContext,
    expression: &Expression,
    place: &Place,
    out: &mut Out,
) -> Result<()> {
    ctx.push_temp_scope();
    let mut statements = Vec::new();
    let lowered = expression.lower_into(ctx, Some(place), &mut statements);
    let temporaries = ctx.pop_temp_scope()?;
    lowered?;
    push_frame(out, statements, temporaries, expression.span.clone());
    Ok(())
}

/// Lower the items of a condition, nesting each one inside the ones before it, with `body`
/// innermost: it runs when every subcondition held, with every binding in scope.
///
/// A bool subcondition lowers to an `if`, and a `let` becomes a two-armed `match` --
/// its pattern, then a wildcard for everything else.
/// `on_fail` is what the failing side of each subcondition runs. It
/// is repeated at every subcondition, so it has to be small: a `while` passes its `break`, and an
/// `if` passes nothing (its `else` follows the whole nest, and the then branch jumps over it).
///
/// A `let`'s temporaries get a frame around its `match`, and so around everything nested in
/// it. They are available through the rest of the condition and the body,
/// and gone before anything that follows -- an `else` in particular. The bindings are
/// dropped by the arm that made them, which is inside that frame.
fn lower_subconditions(
    ctx: &mut LoweringContext,
    subconditions: &[Subcondition],
    on_fail: &dyn Fn() -> Out,
    body: &mut dyn FnMut(&mut LoweringContext) -> Result<execution::Block>,
) -> Result<execution::Block> {
    let Some((first_item, rest)) = subconditions.split_first() else {
        return body(ctx);
    };
    let mut statements = Vec::new();
    // No block of the source ends where these do, so the subcondition stands in for it.
    let span = match first_item {
        Subcondition::Bool(condition) => &condition.span,
        Subcondition::Let { scrutinee, .. } => &scrutinee.span,
    };
    match first_item {
        Subcondition::Bool(condition) => {
            let condition = lower_terminating_condition(ctx, condition, &mut statements)?;
            let then_block = lower_subconditions(ctx, rest, on_fail, body)?;
            let on_fail = on_fail();
            statements.push(execution::Statement::If {
                condition,
                then_block,
                else_block: (!on_fail.is_empty())
                    .then(|| execution::Block::new(on_fail, vec![], span.clone())),
            });
        }
        Subcondition::Let { scrutinee, pattern } => {
            ctx.push_temp_scope();
            let mut frame = Vec::new();
            let match_ = (|| {
                let scrutinee = scrutinee.lower_operand(ctx, &mut frame)?;
                // The values a pattern compares against are materialized before the match.
                let pattern = pattern.lower(ctx, &mut frame)?;
                let matched = lower_subconditions(ctx, rest, on_fail, body)?;
                let otherwise = execution::Block::new(on_fail(), vec![], span.clone());
                Ok(let_match(ctx, scrutinee, pattern, matched, otherwise))
            })();
            let temporaries = ctx.pop_temp_scope()?;
            frame.push(match_?);
            push_frame(&mut statements, frame, temporaries, span.clone());
        }
    }
    Ok(execution::Block::new(statements, vec![], span.clone()))
}

/// `match scrutinee { pattern => matched, _ => otherwise }`, which is what a `let` in a
/// condition is. The wildcard arm is what makes it exhaustive.
fn let_match(
    ctx: &LoweringContext,
    scrutinee: Operand,
    pattern: Pattern,
    matched: execution::Block,
    otherwise: execution::Block,
) -> execution::Statement {
    let wild = Pattern::new_wild(scrutinee.type_.clone(), &scrutinee.span, ctx.definitions());
    let arms = vec![
        execution::Arm {
            pattern,
            guard: None,
            body: matched,
        },
        execution::Arm {
            pattern: wild,
            guard: None,
            body: otherwise,
        },
    ];
    execution::Statement::Match { scrutinee, arms }
}

/// Emit `statements`, in a frame that drops `temporaries` after them if there are any.
fn push_frame(out: &mut Out, statements: Out, temporaries: Vec<LocalId>, scope_end: Span) {
    if temporaries.is_empty() {
        out.extend(statements);
    } else {
        out.push(execution::Statement::TemporaryFrame {
            statements,
            temporaries,
            scope_end,
        });
    }
}

impl WhileLoopExpression {
    /// `while c { body }` is `loop { c; if c { body } else { break } }`, and
    /// `while let p = e { body }` is `loop { match e { p => body, _ => break } }`. A chain
    /// nests one inside the other, each subcondition breaking out of the loop when it fails.
    ///
    /// Writing it out means there is no `while` in the representation at all, and the
    /// condition's temporaries are dropped once per iteration like any other statement's.
    fn lower(&self, ctx: &mut LoweringContext, out: &mut Out) -> Result<Lowered> {
        let label: Option<Label> = self.label.clone().map(Into::into);
        let break_ = || {
            vec![execution::Statement::Break {
                label: label.clone(),
                span: self.while_span.clone(),
            }]
        };
        // The loop is in scope while its own condition is lowered -- `'a: while break 'a {}`
        // targets the loop being built -- but an *unlabelled* jump there is rejected, since
        // this loop's body has not run. A `while` never produces a value, so a `break`
        // inside it cannot carry one either.
        ctx.push_while_condition(label.clone());
        // What the condition leaves alive -- the value of a boolean subcondition -- is dropped at
        // the end of the iteration.
        ctx.push_temp_scope();
        // The body is innermost, so by the time it is lowered every subcondition has been.
        let loop_body = lower_subconditions(ctx, &self.condition.items, &break_, &mut |ctx| {
            ctx.end_while_condition()?;
            ctx.lower_block(&self.body, None)
        });
        let temporaries = ctx.pop_temp_scope();
        ctx.pop_jump_frame()?;

        // There are no temporaries or locals in the outer loop.
        out.push(execution::Statement::Loop {
            label: label.clone(),
            body: execution::Block::new(
                loop_body?.statements,
                temporaries?,
                self.body.close_brace.clone(),
            ),
        });
        Ok(Lowered::Written(None))
    }
}

impl ForLoopExpression {
    /// `for p in e { body }` is
    /// `let iter = into_iter(e); loop { match next(&mut iter) { Some(p) => body, _ => break } }`.
    ///
    /// Analysis bound the two calls and nothing else, so the local, the borrow, the
    /// `Some(..)` and the match are all built here. The `_ => break` arm is what ends the
    /// loop, which leaves no `for` in the representation and no new statement to execute.
    fn lower(&self, ctx: &mut LoweringContext, out: &mut Out) -> Result<Lowered> {
        let label: Option<Label> = self.label.clone().map(Into::into);
        let span = self.iterable.span.clone();
        let (into_iter, iterator_type) = callee(&self.into_iter)?;
        let (next, option_type) = callee(&self.next)?;

        // The iterable and the iterator both live as long as the loop does, so they belong
        // to a frame of their own rather than to the statement around it.
        ctx.push_temp_scope();
        let mut statements = Vec::new();
        // The iterable is evaluated once, and before the loop is pushed -- so a `break` in
        // it targets the loop around the `for` rather than this one.
        let iterable = self.iterable.lower_operand(ctx, &mut statements)?;
        let iter = Place::local(ctx.new_temp(span.clone(), iterator_type.clone()));
        statements.push(Statement::Assign {
            place: iter.clone(),
            value: Rvalue::Call {
                callee: Callee::Function(into_iter),
                arguments: vec![iterable],
                // The desugared calls report the iterable: it is the only part of a `for`
                // the caller wrote that either of them can be attributed to.
                span: span.clone(),
            },
            span: span.clone(),
        });

        // A `for` loop never produces a value, so a `break` inside it cannot carry one.
        ctx.push_loop(label.clone(), None);

        // The `Option` is used for matching, so it has to outlive the arm: it is dropped at
        // the end of the iteration, unlike the borrow the call needed.
        ctx.push_temp_scope();
        let scrutinee = Place::local(ctx.new_temp(span.clone(), option_type.clone()));
        ctx.push_temp_scope();
        let receiver_type = Type::from(RefType::new(iterator_type.clone(), true));
        let receiver = Place::local(ctx.new_temp(span.clone(), receiver_type.clone()));
        let call_temporaries = ctx.pop_temp_scope()?;
        let next_statements = vec![
            Statement::Assign {
                place: receiver.clone(),
                value: Rvalue::Ref {
                    place: Operand::new(iter, span.clone(), iterator_type, ctx.definitions()),
                    kind: BorrowKind::Mut { two_phase: false },
                    span: span.clone(),
                },
                span: span.clone(),
            },
            Statement::Assign {
                place: scrutinee.clone(),
                value: Rvalue::Call {
                    callee: Callee::Function(next),
                    arguments: vec![Operand::new(
                        receiver,
                        span.clone(),
                        receiver_type,
                        ctx.definitions(),
                    )],
                    span: span.clone(),
                },
                span: span.clone(),
            },
        ];
        let mut loop_body = vec![Statement::TemporaryFrame {
            statements: next_statements,
            temporaries: call_temporaries,
            scope_end: span.clone(),
        }];

        ctx.push_temp_scope();
        let mut pattern_statements = Vec::new();
        let pattern = self
            .item_pattern(&option_type, ctx)
            .and_then(|pattern| pattern.lower(ctx, &mut pattern_statements));
        let pattern_temporaries = ctx.pop_temp_scope()?;

        // The item the pattern bound needs no temporary of its own: an arm drops its
        // pattern's bindings once its body is done, which is the end of the iteration.
        ctx.push_temp_scope();
        let body = ctx.lower_block(&self.body, None);
        let body_temporaries = ctx.pop_temp_scope()?;
        ctx.pop_jump_frame()?;
        let pattern = pattern?;
        let mut body = body?;
        body.temporaries.extend(body_temporaries);

        let scrutinee = Operand::new(scrutinee, span.clone(), option_type, ctx.definitions());
        let arms = vec![
            execution::Arm {
                pattern,
                guard: None,
                body,
            },
            execution::Arm {
                pattern: Pattern::new_wild(scrutinee.type_.clone(), &self.span, ctx.definitions()),
                guard: None,
                body: execution::Block::new(
                    vec![Statement::Break {
                        label: label.clone(),
                        span: self.span.clone(),
                    }],
                    vec![],
                    self.span.clone(),
                ),
            },
        ];
        let match_statements = pattern_statements
            .into_iter()
            .chain(once(Statement::Match { scrutinee, arms }))
            .collect_vec();
        if pattern_temporaries.is_empty() {
            loop_body.extend(match_statements);
        } else {
            loop_body.push(Statement::TemporaryFrame {
                statements: match_statements,
                temporaries: pattern_temporaries,
                scope_end: self.body.close_brace.clone(),
            });
        }
        let loop_body_temporaries = ctx.pop_temp_scope()?;

        statements.push(Statement::Loop {
            label,
            body: execution::Block::new(
                loop_body,
                loop_body_temporaries,
                self.body.close_brace.clone(),
            ),
        });
        let temporaries = ctx.pop_temp_scope()?;
        out.push(Statement::TemporaryFrame {
            statements,
            temporaries,
            scope_end: self.body.close_brace.clone(),
        });
        Ok(Lowered::Written(None))
    }

    /// `Some(p)`: what each iteration matches against.
    ///
    /// Not kept in the analysed tree: the `Option` the match destructures is whatever
    /// `next` returns, so the pattern follows from that type.
    fn item_pattern(&self, option_type: &Type, ctx: &mut LoweringContext) -> Result<Pattern> {
        let Type::Enum(option) = option_type else {
            bail!(
                ErrorLevel::Detailed,
                "`Iterator::next` does not return an enum"
            );
        };
        let some = option
            .enum_definition(ctx.definitions(), &Knowns::EMPTY, ErrorLevel::Detailed)?
            .variant(&Ident::new("Some", Span::call_site()))?;
        Pattern::new_tuple_struct_or_variant_with_patterns(
            some.into(),
            vec![self.pattern.clone()],
            &self.pattern.syn_repr.span(),
            ctx.definitions(),
            ErrorLevel::Detailed,
        )
    }
}

/// The function a callable analysis bound names, and the type it returns.
fn callee(callable: &Expression) -> Result<(FunctionDefinition, Type)> {
    let ExpressionKind::FunctionPointer(callable) = &callable.kind else {
        bail!(
            ErrorLevel::Detailed,
            "`for` loop callable was not bound during analysis"
        );
    };
    let return_type = callable.definition.fn_type().return_type().clone();
    Ok((callable.definition.clone(), return_type))
}

/// Write `()` into `place`, for a construct whose value is `()` without an expression that
/// produces it: an `if` with no `else`, a block with no trailing expression.
///
/// Nothing is written when the value is not wanted, or when the place is the one a
/// function returns in: a `()` that is returned is written by the call that receives it.
fn write_unit(
    ctx: &mut LoweringContext,
    place: Option<&Place>,
    span: &Span,
    out: &mut Out,
) -> Result<()> {
    let Some(place) = place else {
        return Ok(());
    };
    if place == ctx.return_place() {
        return Ok(());
    }
    out.push(execution::Statement::Assign {
        place: place.clone(),
        value: Rvalue::Aggregate {
            type_: Type::UNIT,
            memory_layout: Type::UNIT.try_memory_layout(ctx.definitions())?,
            variant_index: None,
            kind: AggregateKind::Tuple,
            operands: Vec::new(),
        },
        span: span.clone(),
    });
    Ok(())
}

impl IfExpression {
    fn lower(
        &self,
        ctx: &mut LoweringContext,
        destination: Destination<'_>,
        out: &mut Out,
    ) -> Result<Lowered> {
        let Some(condition) = self.condition.as_bool() else {
            return self.lower_binding(ctx, destination, out);
        };
        // The condition is a terminating scope: its temporaries are dropped before either
        // branch runs, not at the end of the statement the `if` is part of.
        let condition = lower_terminating_condition(ctx, condition, out)?;
        let span = self.span.clone();
        let place = destination.place(ctx, &span, &self.type_of_branches());
        if self.else_branch()?.is_none() {
            // An `if` without an `else` is `()` whichever way the condition goes.
            write_unit(ctx, place.as_ref(), &span, out)?;
        }
        let then_block = ctx.lower_block(&self.then, place.as_ref())?;
        let else_block = match self.else_branch()? {
            Some(else_) => {
                let mut else_out = Vec::new();
                else_.lower_into(ctx, place.as_ref(), &mut else_out)?;
                // Locals are in the inner block.
                Some(execution::Block::new(else_out, vec![], else_.span.clone()))
            }
            None => None,
        };
        out.push(execution::Statement::If {
            condition,
            then_block,
            else_block,
        });
        Ok(Lowered::Written(place))
    }

    /// Lower an `if` whose condition has a `let` in it: `if let p = e`, or a chain.
    ///
    /// The subconditions nest, with the then branch innermost -- see [`lower_subconditions`]. What is left
    /// is the `else`, which has to run when *any* subcondition fails, and only after the bindings
    /// and temporaries of the subconditions before it are gone. So it goes after the whole nest,
    /// and the then branch jumps over it:
    ///
    /// ```text
    /// 'end: {
    ///     <subconditions, innermost: { then; break 'end }>
    ///     else
    /// }
    /// ```
    ///
    /// The jump leaves through the nest, which drops those bindings and temporaries on its
    /// way like any other `break` does. The label cannot be referred to in the source code.
    ///
    /// A lone `let` with no temporaries has nothing for its `else` to wait for, and keeps
    /// the plain form: a two-armed `match` with the `else` as its wildcard arm.
    fn lower_binding(
        &self,
        ctx: &mut LoweringContext,
        destination: Destination<'_>,
        out: &mut Out,
    ) -> Result<Lowered> {
        let span = &self.span;
        let subconditions = &*self.condition.items;
        // Allocated before any subcondition: a temporary created inside one would be dropped with
        // it, before the caller reads the value.
        let place = destination.place(ctx, span, &self.type_of_branches());
        let Some(else_) = self.else_branch()? else {
            // Nothing runs when a subcondition fails, so there is nothing to route. The
            // value is `()` either way.
            write_unit(ctx, place.as_ref(), span, out)?;
            let nest = lower_subconditions(ctx, subconditions, &Vec::new, &mut |ctx| {
                self.lower_then(ctx, place.as_ref())
            })?;
            out.extend(nest.statements);
            return Ok(Lowered::Written(place));
        };

        let label = ctx.new_label(span.clone());
        let skip_else = || execution::Statement::Break {
            label: Some(label.clone()),
            span: span.clone(),
        };
        let mut nest = Vec::new();
        if let [Subcondition::Let { scrutinee, pattern }] = subconditions {
            // Whether this needs the jump is only known once it is clear that the subcondition has
            // temporaries, so it is lowered here rather than by `lower_subconditions`.
            ctx.push_temp_scope();
            let mut frame = Vec::new();
            let lowered = (|| {
                let scrutinee = scrutinee.lower_operand(ctx, &mut frame)?;
                let pattern = pattern.lower(ctx, &mut frame)?;
                let then_block = self.lower_then(ctx, place.as_ref())?;
                Ok((scrutinee, pattern, then_block))
            })();
            let temporaries = ctx.pop_temp_scope()?;
            let (scrutinee, pattern, mut then_block) = lowered?;
            if temporaries.is_empty() {
                let else_block = Self::lower_else(ctx, else_, place.as_ref())?;
                out.extend(frame);
                out.push(let_match(ctx, scrutinee, pattern, then_block, else_block));
                return Ok(Lowered::Written(place));
            }
            then_block.statements.push(skip_else());
            let scope_end = scrutinee.span.clone();
            let otherwise = execution::Block::empty(scope_end.clone());
            frame.push(let_match(ctx, scrutinee, pattern, then_block, otherwise));
            push_frame(&mut nest, frame, temporaries, scope_end);
        } else {
            nest = lower_subconditions(ctx, subconditions, &Vec::new, &mut |ctx| {
                let mut then_block = self.lower_then(ctx, place.as_ref())?;
                then_block.statements.push(skip_else());
                Ok(then_block)
            })?
            .statements;
        }

        // The `else` keeps the frame for its own temporaries: as temporaries of the labeled
        // block they would be dropped on the way out of the then branch as well.
        let else_block = Self::lower_else(ctx, else_, place.as_ref())?;
        push_frame(
            &mut nest,
            else_block.statements,
            else_block.temporaries,
            else_block.scope_end,
        );
        out.push(execution::Statement::LabeledBlock {
            label,
            body: execution::Block::new(nest, vec![], span.clone()),
        });
        Ok(Lowered::Written(place))
    }

    /// Lower the `else` branch as a block of its own, holding its own temporaries.
    fn lower_else(
        ctx: &mut LoweringContext,
        else_: &Expression,
        place: Option<&Place>,
    ) -> Result<execution::Block> {
        ctx.push_temp_scope();
        let mut statements = Vec::new();
        let lowered = else_.lower_into(ctx, place, &mut statements);
        let temporaries = ctx.pop_temp_scope()?;
        lowered?;
        Ok(execution::Block::new(
            statements,
            temporaries,
            else_.span.clone(),
        ))
    }

    fn lower_then(
        &self,
        ctx: &mut LoweringContext,
        place: Option<&Place>,
    ) -> Result<execution::Block> {
        ctx.push_temp_scope();
        let then_block = ctx.lower_block(&self.then, place);
        let then_temporaries = ctx.pop_temp_scope()?;
        let mut then_block = then_block?;
        then_block.temporaries.extend(then_temporaries);
        Ok(then_block)
    }
}

impl MatchExpression {
    fn lower(
        &self,
        ctx: &mut LoweringContext,
        destination: Destination<'_>,
        out: &mut Out,
    ) -> Result<Lowered> {
        let scrutinee = self.base.lower_operand(ctx, out)?;
        let span = self.span.clone();
        let arm_type = self
            .arms
            .first()
            .map_or(Type::UNIT, |arm| arm.body.type_.clone());
        let place = destination.place(ctx, &span, &arm_type);

        ctx.push_temp_scope();
        let mut pattern_statements = Vec::new();
        let patterns = self.lower_arm_patterns(ctx, &mut pattern_statements);
        let pattern_temporaries = ctx.pop_temp_scope()?;

        let mut arms = Vec::new();
        for (arm, lowered_pattern) in self.arms.iter().zip(patterns?) {
            // Only the temporaries the arm's body needed: an arm's pattern bindings are
            // not among them, since execution drops those from the pattern itself.
            ctx.push_temp_scope();
            let result = self.lower_arm(arm, ctx, place.as_ref());
            let arm_temporaries = ctx.pop_temp_scope()?;

            let (guard, arm_statements) = result?;

            arms.push(execution::Arm {
                pattern: lowered_pattern,
                guard,
                body: execution::Block::new(arm_statements, arm_temporaries, arm.body.span.clone()),
            });
        }
        let statements = pattern_statements
            .into_iter()
            .chain(once(execution::Statement::Match { scrutinee, arms }))
            .collect_vec();
        if pattern_temporaries.is_empty() {
            out.extend(statements);
        } else {
            out.push(execution::Statement::TemporaryFrame {
                statements,
                temporaries: pattern_temporaries,
                scope_end: span,
            });
        }
        Ok(Lowered::Written(place))
    }

    fn lower_arm_patterns(
        &self,
        ctx: &mut LoweringContext,
        pattern_statements: &mut Out,
    ) -> Result<Vec<Pattern>> {
        // The values the pattern compares against are materialized before the match.
        let mut patterns = Vec::new();
        for arm in &self.arms {
            patterns.push(arm.pattern.lower(ctx, pattern_statements)?);
        }
        Ok(patterns)
    }

    fn lower_arm(
        &self,
        arm: &MatchArm,
        ctx: &mut LoweringContext,
        place: Option<&Place>,
    ) -> Result<(Option<Guard>, Vec<Statement>)> {
        let guard = match &arm.guard {
            Some(guard) => {
                let mut guard_out = Vec::new();
                let condition = guard.lower_operand(ctx, &mut guard_out)?;
                // Guard cannot introduce locals.
                Some(execution::Guard {
                    block: execution::Block::new(guard_out, vec![], guard.span.clone()),
                    condition,
                })
            }
            None => None,
        };
        let mut arm_statements = Vec::new();
        arm.body.lower_into(ctx, place, &mut arm_statements)?;
        Ok((guard, arm_statements))
    }
}

impl StructOrVariantExpression {
    fn lower(&self, ctx: &mut LoweringContext, self_type: &Type, out: &mut Out) -> Result<Lowered> {
        let fields = self.definition.fields();
        // A union literal names exactly one field, checked during analysis, and only that
        // field's bytes are written. The other fields are the same bytes read differently,
        // so there is nothing else to fill in.
        if let StructVariantOrUnionDefinition::Union(definition) = &self.definition {
            let field = self
                .fields
                .first()
                .context(ErrorLevel::Detailed, "union literal without a field")?;
            let field_index = fields.field_index(&field.member)?;
            let operand = field.value.lower_operand(ctx, out)?;
            return Ok(Lowered::Value(Rvalue::Aggregate {
                kind: AggregateKind::Union {
                    definition: definition.clone(),
                    field_index,
                },
                type_: self_type.clone(),
                memory_layout: self_type.try_memory_layout(ctx.definitions())?,
                variant_index: None,
                operands: vec![operand],
            }));
        }

        // Operands go in declaration order, whatever order the literal listed them in.
        let mut operands: Vec<Option<Operand>> = vec![None; fields.len()];
        for field in &self.fields {
            let index = fields.field_index(&field.member)?;
            operands[index] = Some(field.value.lower_operand(ctx, out)?);
        }

        // `..base` fills whatever the literal left out, by copying each missing field.
        if let Some(rest) = &self.rest {
            let rest = rest.lower_operand(ctx, out)?;
            for (index, operand) in operands.iter_mut().enumerate() {
                if operand.is_none() {
                    let projection = match fields.field_name(index)? {
                        Some(name) => Projection::named_field(index, name.clone()),
                        None => Projection::unnamed_field(index),
                    };
                    *operand = Some(Operand::new(
                        rest.place.clone().project(projection),
                        rest.span.clone(),
                        fields.field_at_index(index)?.type_().clone(),
                        ctx.definitions(),
                    ));
                }
            }
        }

        let operands = operands
            .into_iter()
            .enumerate()
            .map(|(index, operand)| {
                operand.ok_or_else(|| {
                    crate::Error::new(
                        crate::ErrorId::MissingField,
                        &self.span,
                        format!("field {index} has no value"),
                        "missing field",
                        ErrorLevel::Detailed,
                    )
                })
            })
            .collect::<Result<Vec<_>>>()?;
        // Narrowed here rather than carried: an aggregate names the form it builds, and
        // the braced syntax this came from covers more than an aggregate kind does.
        let kind = match &self.definition {
            StructVariantOrUnionDefinition::Struct(definition) => {
                AggregateKind::StructOrVariant(definition.clone().into())
            }
            StructVariantOrUnionDefinition::Variant(definition) => {
                AggregateKind::StructOrVariant(definition.clone().into())
            }
            StructVariantOrUnionDefinition::Union(_) => {
                bail!(
                    ErrorLevel::Detailed,
                    "union aggregate reached struct lowering"
                )
            }
        };
        Ok(Lowered::Value(Rvalue::Aggregate {
            kind,
            type_: self_type.clone(),
            memory_layout: self_type.try_memory_layout(ctx.definitions())?,
            variant_index: self.definition.as_variant().map(|v| v.index()),
            operands,
        }))
    }
}

impl RangeExpression {
    /// A range is a literal of the struct analysis chose for it: the bounds that were written
    /// are its fields, in declaration order like any other aggregate's operands.
    ///
    /// `RangeInclusive` has one more field, `exhausted`, private to `core`. A range written
    /// out has not been iterated, so it starts `false`, as `RangeInclusive::new` sets it.
    fn lower(&self, ctx: &mut LoweringContext, self_type: &Type, out: &mut Out) -> Result<Lowered> {
        let fields = self.definition.fields();
        let mut operands: Vec<Option<Operand>> = vec![None; fields.len()];
        for (name, bound) in self.limits() {
            let index = fields.field_index(&field_member(name))?;
            operands[index] = Some(bound.lower_operand(ctx, out)?);
        }
        if self.start.is_some() && self.is_inclusive {
            let index = fields.field_index(&field_member("exhausted"))?;
            let place = Place::local(ctx.new_temp(self.span.clone(), Type::BOOL));
            out.push(execution::Statement::Assign {
                place: place.clone(),
                value: Rvalue::Literal(syn::Lit::Bool(syn::LitBool::new(false, self.span.clone()))),
                span: self.span.clone(),
            });
            operands[index] = Some(Operand::new(
                place,
                self.span.clone(),
                Type::BOOL,
                ctx.definitions(),
            ));
        }
        let operands = operands
            .into_iter()
            .enumerate()
            .map(|(index, operand)| {
                operand.with_context(ErrorLevel::Detailed, || {
                    format!("range field {index} has no value")
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Lowered::Value(Rvalue::Aggregate {
            kind: AggregateKind::StructOrVariant(self.definition.clone().into()),
            type_: self_type.clone(),
            memory_layout: self_type.try_memory_layout(ctx.definitions())?,
            variant_index: None,
            operands,
        }))
    }
}
