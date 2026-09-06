//! The things that produce a value.

use {
    crate::{
        definitions::{ConstDefinition, FunctionDefinition, StructOrVariantDefinition},
        error::{ErrorLevel, Result},
        execution::place::{Operand, Place},
        packages::Definitions,
        type_::Type,
        type_check::MacroKind,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
};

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
        mutable: bool,
    },
    Call {
        callee: Callee,
        arguments: Vec<Operand>,
    },
    Cast {
        operand: Operand,
        to: Type,
    },
    /// Build a tuple, struct or enum variant.
    ///
    /// One operand per field, **in declaration order**, which is also memory order: a field's
    /// offset is the sum of the sizes of the fields before it. Named and unnamed fields are
    /// therefore the same thing here -- lowering resolves a field name to its position, and a
    /// struct literal written out of order is reordered. A `..base` is expanded into explicit
    /// copies from `base`, so nothing of it survives either.
    Aggregate {
        kind: AggregateKind,
        operands: Vec<Operand>,
    },
    /// A literal. Its type is the type of the place being assigned.
    Literal(syn::Lit),
    FunctionPointer(FunctionDefinition),
    Const(ConstDefinition),
    /// One of the handful of macros the interpreter implements natively.
    Macro {
        kind: MacroKind,
        arguments: Vec<Operand>,
    },
}

/// What a call calls.
#[derive(Debug, Clone)]
pub enum Callee {
    /// A function named at the call site.
    Function(FunctionDefinition),
    /// A function value held in a place.
    Place(Operand),
}

#[derive(Debug, Clone)]
pub enum AggregateKind {
    Tuple,
    StructOrVariant(StructOrVariantDefinition),
}

impl Rvalue {
    /// Visit every place this rvalue mentions, including those in a short-circuit block.
    pub fn for_each_place(&self, f: &mut impl FnMut(&Place)) {
        match self {
            Rvalue::Place(operand) | Rvalue::Cast { operand, .. } => operand.for_each_place(f),
            Rvalue::Ref { place, .. } => place.for_each_place(f),
            Rvalue::Call { callee, arguments } => {
                if let Callee::Place(operand) = callee {
                    operand.for_each_place(f);
                }
                for argument in arguments {
                    argument.for_each_place(f);
                }
            }
            Rvalue::Aggregate {
                operands: arguments,
                ..
            }
            | Rvalue::Macro { arguments, .. } => {
                for argument in arguments {
                    argument.for_each_place(f);
                }
            }
            Rvalue::Literal(_) | Rvalue::FunctionPointer(_) | Rvalue::Const(_) => {}
        }
    }
}

impl Rvalue {
    pub(super) fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(match self {
            // Places carry no types: a local id, a list of positions, and a span.
            Rvalue::Place(operand) => {
                Rvalue::Place(operand.substitute_params(context, span, mapping, error_level)?)
            }
            Rvalue::Ref { place, mutable } => Rvalue::Ref {
                place: place.clone(),
                mutable: *mutable,
            },
            Rvalue::Call { callee, arguments } => Rvalue::Call {
                callee: match callee {
                    Callee::Function(function) => Callee::Function(function.substitute_params(
                        context,
                        span,
                        mapping,
                        None,
                        error_level,
                    )?),
                    Callee::Place(operand) => Callee::Place(operand.substitute_params(
                        context,
                        span,
                        mapping,
                        error_level,
                    )?),
                },
                arguments: arguments
                    .iter()
                    .map(|v| v.substitute_params(context, span, mapping, error_level))
                    .collect::<Result<Vec<_>>>()?,
            },
            Rvalue::Cast { operand, to } => Rvalue::Cast {
                operand: operand.substitute_params(context, span, mapping, error_level)?,
                to: to.substitute_params(context, span, mapping, error_level)?,
            },
            Rvalue::Aggregate { kind, operands } => Rvalue::Aggregate {
                kind: match kind {
                    AggregateKind::Tuple => AggregateKind::Tuple,
                    AggregateKind::StructOrVariant(definition) => AggregateKind::StructOrVariant(
                        definition.substitute_params(context, span, mapping, error_level)?,
                    ),
                },
                operands: operands
                    .iter()
                    .map(|v| v.substitute_params(context, span, mapping, error_level))
                    .collect::<Result<Vec<_>>>()?,
            },
            Rvalue::Literal(literal) => Rvalue::Literal(literal.clone()),
            Rvalue::FunctionPointer(function) => Rvalue::FunctionPointer(
                function.substitute_params(context, span, mapping, None, error_level)?,
            ),
            Rvalue::Const(definition) => Rvalue::Const(definition.substitute_params(
                context,
                span,
                mapping,
                None,
                error_level,
            )?),
            Rvalue::Macro { kind, arguments } => Rvalue::Macro {
                kind: *kind,
                arguments: arguments
                    .iter()
                    .map(|v| v.substitute_params(context, span, mapping, error_level))
                    .collect::<Result<Vec<_>>>()?,
            },
        })
    }
}
