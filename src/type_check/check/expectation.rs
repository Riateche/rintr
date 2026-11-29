use crate::{infer::InferTable, type_::Type};

/// What the surroundings of an expression say about its type before it is checked.
///
/// An expectation is a hint. It lets an expression pick a type it could not pick on its
/// own -- an unsuffixed literal takes the integer type that is expected of it -- but
/// nothing here requires the expression to end up with that type. Whoever passes an
/// expectation down and needs it to hold coerces or unifies afterwards.
#[derive(Debug, Clone)]
pub enum Expectation {
    /// Nothing is known.
    None,
    /// The expression is used where this type is needed, possibly after a coercion.
    HasType(Type),
    /// The expression will be cast to this type, or is borrowed where a reference to this
    /// unsized type is needed. It says what the expression should look like, not what its
    /// type is: `1 as u8` wants `1` to be a `u8`, and `&[1, 2]` used as a `&[u8]` wants
    /// the items to be `u8`, though the array is not a slice.
    Castable(Type),
}

impl Expectation {
    pub fn has_type(type_: &Type) -> Self {
        Self::HasType(type_.clone())
    }

    /// The expectation for an expression that is borrowed where a reference to `target` is
    /// expected.
    pub fn rvalue_hint(target: Type) -> Self {
        match target {
            Type::Slice(_) | Type::Str | Type::Dyn(_) => Self::Castable(target),
            _ => Self::HasType(target),
        }
    }

    /// The type the expression is expected to have or to be cast to, as far as it is known.
    pub fn to_option(&self, table: &InferTable) -> Option<Type> {
        match self {
            Expectation::None => None,
            Expectation::HasType(type_) | Expectation::Castable(type_) => {
                Some(table.resolve(type_))
            }
        }
    }

    /// The type the expression is expected to have, as far as it is known.
    pub fn only_has_type(&self, table: &InferTable) -> Option<Type> {
        match self {
            Expectation::None | Expectation::Castable(_) => None,
            Expectation::HasType(type_) => Some(table.resolve(type_)),
        }
    }
}
