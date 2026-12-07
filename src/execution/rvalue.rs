//! The things that produce a value.

use {
    crate::{
        definitions::{
            ConstDefinition, ConstParameterValue, FunctionDefinition, Knowns, StaticDefinition,
            StructOrVariantDefinition, SubstitutionContext, UnionDefinition, WrittenGenerics,
        },
        error::Result,
        execution::place::{Operand, Place},
        layout::MemoryLayout,
        type_::Type,
        type_check::CastAction,
        vtable::vtable_layout,
    },
    proc_macro2::Span,
    std::sync::Arc,
};

/// The vtable slot of `function`, if it is a method of a trait declared for a trait object
/// that has one.
fn dyn_method_slot(
    function: &FunctionDefinition,
    context: SubstitutionContext<'_>,
) -> Result<Option<usize>> {
    let (Some(Type::Dyn(dyn_)), Some(trait_)) = (function.self_type(), function.trait_instance())
    else {
        return Ok(None);
    };
    let layout = vtable_layout(
        dyn_,
        context.definitions,
        &Knowns::EMPTY,
        context.error_level,
    )?;
    Ok(layout.slot(trait_.trait_().trait_path(), function.ident()))
}

/// A computation whose result is written into the place of the enclosing
/// [`Statement::Assign`](crate::execution::Statement::Assign).
///
/// Note what is absent. Method calls and indexing must have been promoted to `Call` during
/// analysis; arithmetic and comparison operators likewise. Field access is a
/// [`Projection`](crate::execution::Projection) on a place. `&&` and `||` are gone too:
/// they short-circuit, so lowering turns them into an
/// [`If`](crate::execution::Statement::If) whose branches assign to the same place, which
/// leaves no binary operator in the representation at all.
#[derive(Debug, Clone)]
pub enum Rvalue {
    /// Copy a place.
    Place(Operand),
    /// Take the address of a place.
    Ref {
        place: Operand,
        kind: BorrowKind,
        /// The borrow expression itself, which is what a borrow error points at.
        span: Span,
    },
    Call {
        callee: Callee,
        arguments: Vec<Operand>,
        /// What the call reports as its call site: the callee path, or the method name for a
        /// call written as `a.b()`, `a + b` or `a?`. This is what a `#[track_caller]` callee
        /// sees through `Location::caller()`, so it follows what `rustc` points at.
        span: Span,
    },
    /// Convert a value, in the one way analysis chose: see [`CastAction`].
    Cast {
        operand: Operand,
        action: CastAction,
        /// The type the value is made into, as the source writes it after `as`: with its
        /// lifetimes. The type analysis found, for a conversion that is not written.
        destination_type: Type,
        span: Span,
    },
    /// Build a tuple, struct or enum variant.
    ///
    /// One operand per field, **in declaration order**. Named and unnamed fields are
    /// the same thing here -- lowering resolves a field name to its position, and a
    /// struct literal written out of order is reordered. A `..base` is expanded into explicit
    /// copies from `base`, so nothing of it survives either.
    Aggregate {
        kind: AggregateKind,
        type_: Type,
        memory_layout: Option<Arc<MemoryLayout>>,
        variant_index: Option<usize>,
        operands: Vec<Operand>,
    },
    /// Build an array by copying one value into every element, `[value; count]`.
    ///
    /// Not an `Aggregate` with `count` copies of the operand: the operand is evaluated and
    /// consumed once, and `count` may still be a const parameter at lowering time, resolved
    /// by `substitute_params` per call site.
    Repeat {
        operand: Operand,
        count: ConstParameterValue,
    },
    /// A literal. Its type is the type of the place being assigned.
    Literal(syn::Lit),
    ConstParameterValue(ConstParameterValue),
    FunctionPointer(FunctionDefinition),
    Const(ConstDefinition),
    /// The address of a static's memory, initializing it on first use.
    ///
    /// Lowering makes a use of a static a dereference of this, so that it is a place like
    /// any other: reading it copies out of the static's memory, and writing or borrowing it
    /// reaches that memory itself.
    StaticAddress(StaticDefinition),
    /// The address of the memory a const's value is kept in, evaluating it on first use.
    ///
    /// For a const lowering made up for a value that has to stay where it is -- see
    /// [`ConstDefinition::generated`]. Used like [`Self::StaticAddress`]: the value is the
    /// dereference of this.
    ConstAddress(ConstDefinition),
}

/// How an [`Rvalue::Ref`] borrows its place.
///
/// Execution takes the address the same way for all of them. The difference is what the
/// borrow checker makes of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorrowKind {
    /// `&place`
    Shared,
    /// `&mut place`
    Mut {
        /// The borrow only reserves the place until the reference is first used, and the
        /// place can still be read in between. That is what allows `v.push(v.len())`: the
        /// receiver is borrowed before the other arguments are evaluated.
        ///
        /// Set for the borrows `rustc` treats this way: the receiver of a method call, the
        /// left side of an overloaded compound assignment, and a mutable reference
        /// reborrowed to be passed as an argument.
        two_phase: bool,
    },
    /// `&raw const place`: a pointer, which the borrow checker does not track.
    RawConst,
    /// `&raw mut place`: a pointer, which the borrow checker does not track.
    RawMut,
}

impl BorrowKind {
    pub fn is_mutable(self) -> bool {
        match self {
            BorrowKind::Shared | BorrowKind::RawConst => false,
            BorrowKind::Mut { .. } | BorrowKind::RawMut => true,
        }
    }
}

/// What a call calls.
#[derive(Debug, Clone)]
pub enum Callee {
    /// A function named at the call site, with the lifetimes it is named with.
    Function(FunctionDefinition, WrittenGenerics),
    /// A function value held in a place.
    Place(Operand),
    /// A method of a trait object: the function pointer is in the vtable the receiver
    /// carries, at this slot. The receiver is the first argument.
    VtableSlot {
        slot: usize,
        /// The method as the trait declares it, with the trait object for `Self`. The call
        /// does not run it: its signature is what the borrow checker reads.
        method: FunctionDefinition,
    },
}

#[derive(Debug, Clone)]
pub enum AggregateKind {
    Tuple,
    StructOrVariant(StructOrVariantDefinition),
    /// A union holds one operand, for the single field the literal named. Which field that
    /// is travels here rather than in `variant_index`: a union has no discriminant, and the
    /// operand's position says nothing about the field's.
    Union {
        definition: UnionDefinition,
        field_index: usize,
    },
    Array,
}

impl Rvalue {
    /// Visit every place this rvalue mentions, including those in a short-circuit block.
    pub fn try_for_each_place(&self, f: &mut impl FnMut(&Place) -> Result<()>) -> Result<()> {
        match self {
            Rvalue::Place(operand)
            | Rvalue::Cast { operand, .. }
            | Rvalue::Repeat { operand, .. } => operand.try_for_each_place(f)?,
            Rvalue::Ref { place, .. } => place.try_for_each_place(f)?,
            Rvalue::Call {
                callee, arguments, ..
            } => {
                if let Callee::Place(operand) = callee {
                    operand.try_for_each_place(f)?;
                }
                for argument in arguments {
                    argument.try_for_each_place(f)?;
                }
            }
            Rvalue::Aggregate {
                operands: arguments,
                ..
            } => {
                for argument in arguments {
                    argument.try_for_each_place(f)?;
                }
            }
            Rvalue::Literal(_)
            | Rvalue::FunctionPointer(_)
            | Rvalue::Const(_)
            | Rvalue::StaticAddress(_)
            | Rvalue::ConstAddress(_)
            | Rvalue::ConstParameterValue(_) => {}
        }
        Ok(())
    }
}

impl Rvalue {
    pub(super) fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(match self {
            // Places carry no types: a local id, a list of positions, and a span.
            Rvalue::Place(operand) => Rvalue::Place(operand.substitute_params(context)?),
            Rvalue::Ref { place, kind, span } => Rvalue::Ref {
                place: place.clone(),
                kind: *kind,
                span: span.clone(),
            },
            Rvalue::Call {
                callee,
                arguments,
                span,
            } => Rvalue::Call {
                callee: match callee {
                    Callee::Function(function, written) => {
                        let function = function.substitute_params(context)?;
                        // `Self` may have become a trait object only now, as with
                        // `impl<T: ?Sized + Debug> Debug for &T` used for `&dyn Debug`:
                        // the method is then taken from the vtable.
                        match dyn_method_slot(&function, context)? {
                            Some(slot) => Callee::VtableSlot {
                                slot,
                                method: function,
                            },
                            None => Callee::Function(function, written.substitute_params(context)?),
                        }
                    }
                    Callee::Place(operand) => Callee::Place(operand.substitute_params(context)?),
                    // A slot index mentions no type and no place, and the method is not
                    // read again once the body has been checked.
                    Callee::VtableSlot { slot, method } => Callee::VtableSlot {
                        slot: *slot,
                        method: method.clone(),
                    },
                },
                arguments: arguments
                    .iter()
                    .map(|v| v.substitute_params(context))
                    .collect::<Result<Vec<_>>>()?,
                span: span.clone(),
            },
            Rvalue::Cast {
                operand,
                action,
                destination_type,
                span,
            } => Rvalue::Cast {
                operand: operand.substitute_params(context)?,
                destination_type: destination_type.substitute_params(context)?,
                action: action
                    .substitute_params(context)?
                    .resolve_vtable(context.definitions, span)?,
                span: span.clone(),
            },
            Rvalue::Aggregate {
                kind,
                type_,
                memory_layout: _,
                variant_index,
                operands,
            } => {
                let type_ = type_.substitute_params(context)?;
                Rvalue::Aggregate {
                    kind: match kind {
                        AggregateKind::Tuple => AggregateKind::Tuple,
                        AggregateKind::Array => AggregateKind::Array,
                        AggregateKind::StructOrVariant(definition) => {
                            AggregateKind::StructOrVariant(definition.substitute_params(context)?)
                        }
                        AggregateKind::Union {
                            definition,
                            field_index,
                        } => AggregateKind::Union {
                            definition: definition.substitute_params(context)?,
                            field_index: *field_index,
                        },
                    },
                    memory_layout: type_.try_memory_layout(context.definitions)?,
                    type_,
                    variant_index: *variant_index,
                    operands: operands
                        .iter()
                        .map(|v| v.substitute_params(context))
                        .collect::<Result<Vec<_>>>()?,
                }
            }
            Rvalue::Repeat { operand, count } => Rvalue::Repeat {
                operand: operand.substitute_params(context)?,
                count: count.substitute_params(context.mapping),
            },
            Rvalue::Literal(literal) => Rvalue::Literal(literal.clone()),
            Rvalue::FunctionPointer(function) => {
                Rvalue::FunctionPointer(function.substitute_params(context)?)
            }
            Rvalue::Const(definition) => Rvalue::Const(definition.substitute_params(context)?),
            // A static is never generic.
            Rvalue::StaticAddress(definition) => Rvalue::StaticAddress(definition.clone()),
            Rvalue::ConstAddress(definition) => {
                Rvalue::ConstAddress(definition.substitute_params(context)?)
            }
            Rvalue::ConstParameterValue(param) => {
                Rvalue::ConstParameterValue(param.substitute_params(context.mapping))
            }
        })
    }
}
