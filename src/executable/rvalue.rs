//! The things that produce a value.

use {
    crate::{
        analysis::MacroKind,
        definitions::{ConstDefinition, FunctionDefinition, StructOrVariantDefinition},
        executable::Place,
        type_::Type,
    },
    serde::{Deserialize, Serialize},
};

/// A computation whose result is written into the place of the enclosing
/// [`Statement::Assign`](crate::executable::Statement::Assign).
///
/// Note what is absent. Method calls and indexing must have been promoted to `Call` during
/// analysis; arithmetic and comparison operators likewise. Field access is a
/// [`Projection`](crate::executable::Projection) on a place. `&&` and `||` are gone too:
/// they short-circuit, so lowering turns them into an
/// [`If`](crate::executable::Statement::If) whose branches assign to the same place, which
/// leaves no binary operator in the representation at all.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Rvalue {
    /// Copy a place.
    Place(Place),
    /// Take the address of a place.
    Ref {
        place: Place,
        mutable: bool,
    },
    Call {
        callee: Callee,
        arguments: Vec<Place>,
    },
    Cast {
        operand: Place,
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
        operands: Vec<Place>,
    },
    /// A literal. Its type is the type of the place being assigned.
    Literal(syn::Lit),
    FunctionPointer(FunctionDefinition),
    Const(ConstDefinition),
    /// One of the handful of macros the interpreter implements natively.
    Macro {
        kind: MacroKind,
        arguments: Vec<Place>,
    },
}

/// What a call calls.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Callee {
    /// A function named at the call site.
    Function(FunctionDefinition),
    /// A function value held in a place.
    Place(Place),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AggregateKind {
    Tuple,
    StructOrVariant(StructOrVariantDefinition),
}

impl Rvalue {
    /// Visit every place this rvalue mentions, including those in a short-circuit block.
    pub fn for_each_place(&self, f: &mut impl FnMut(&Place)) {
        match self {
            Rvalue::Place(place) | Rvalue::Cast { operand: place, .. } => place.for_each_place(f),
            Rvalue::Ref { place, .. } => place.for_each_place(f),
            Rvalue::Call { callee, arguments } => {
                if let Callee::Place(place) = callee {
                    place.for_each_place(f);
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
