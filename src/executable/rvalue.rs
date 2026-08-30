//! The things that produce a value.

use {
    crate::{
        analysis::MacroKind,
        definitions::{ConstDefinition, FunctionDefinition, StructOrVariantDefinition},
        executable::{Block, Place},
        type_::Type,
    },
    serde::{Deserialize, Serialize},
};

/// A computation whose result is written into the place of the enclosing
/// [`Statement::Assign`](crate::executable::Statement::Assign).
///
/// Note what is absent: no method calls and no indexing (both must have been promoted to
/// `Call` during analysis), no arithmetic or comparison operators (likewise), and no field
/// access (that is a [`Projection`](crate::executable::Projection) on a place).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Rvalue {
    /// Copy a place.
    Use(Place),
    /// Take the address of a place.
    Ref {
        place: Place,
        mutable: bool,
    },
    Call {
        function: FunctionDefinition,
        arguments: Vec<Place>,
    },
    Cast {
        operand: Place,
        to: Type,
    },
    /// Build a tuple, struct or enum variant.
    ///
    /// One operand per field, in declaration order. A struct expression's `..base` is
    /// resolved during lowering into explicit copies from `base`, so there is nothing left
    /// of it here.
    Aggregate {
        kind: AggregateKind,
        operands: Vec<Place>,
    },
    /// A literal. Its type is the type of the place being assigned.
    Literal(syn::Lit),
    FunctionPointer(FunctionDefinition),
    Const(ConstDefinition),
    /// `&&` or `||`.
    ///
    /// The only binary operator left: every other one is overloadable and became a `Call`.
    /// These two short-circuit, so the right-hand side stays a block that runs only when the
    /// left side did not already decide the answer. It assigns to the same place.
    Logical {
        op: LogicalOp,
        left: Place,
        right: Block,
    },
    /// One of the handful of macros the interpreter implements natively.
    Macro {
        kind: MacroKind,
        arguments: Vec<Place>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogicalOp {
    And,
    Or,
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
            Rvalue::Use(place) | Rvalue::Cast { operand: place, .. } => place.for_each_place(f),
            Rvalue::Ref { place, .. } => place.for_each_place(f),
            Rvalue::Call { arguments, .. }
            | Rvalue::Aggregate {
                operands: arguments,
                ..
            }
            | Rvalue::Macro { arguments, .. } => {
                for argument in arguments {
                    argument.for_each_place(f);
                }
            }
            Rvalue::Literal(_) | Rvalue::FunctionPointer(_) | Rvalue::Const(_) => {}
            Rvalue::Logical { left, right, .. } => {
                left.for_each_place(f);
                right.for_each_place(f);
            }
        }
    }
}
