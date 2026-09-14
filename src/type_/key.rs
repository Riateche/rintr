//! Keys under which `impl` blocks are indexed.

use {
    crate::{
        scope_path::ScopePath,
        type_::{NumericType, Type},
    },
    serde::{Deserialize, Serialize},
};

/// The shape of a type, with every "could be anything" position erased.
///
/// Impl registries are indexed by this rather than by [`Type`]: an `impl<T> Foo for Vec<T>`
/// has to be findable when looking up `Vec<u8>`, so generic arguments are dropped and
/// anything not yet pinned down -- a type parameter, an associated type, an inference
/// variable -- collapses to [`TypeKey::Any`]. It narrows candidates; it does not decide
/// applicability, which is what `check_trait_impl` is for.
///
/// This used to be a `Type` whose erased positions held a fake type parameter named `__`,
/// declared in a virtual language-prelude scope purely so it would compare equal to itself.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TypeKey {
    /// A type parameter, an associated type, or an inference variable: matches anything.
    Any,
    Numeric(NumericType),
    Str,
    Never,
    Slice(Box<TypeKey>),
    /// The length is deliberately dropped.
    Array(Box<TypeKey>),
    Tuple(Vec<TypeKey>),
    /// Generic arguments are deliberately dropped --
    /// the path alone identifies the enum or struct.
    Enum(ScopePath),
    Struct(ScopePath),
    Fn {
        arguments: Vec<TypeKey>,
        return_type: Box<TypeKey>,
    },
    Ref(Box<TypeKey>),
    RefMut(Box<TypeKey>),
    Pointer {
        target: Box<TypeKey>,
        is_mutable: bool,
    },
}

impl TypeKey {
    /// The key this type is indexed under, and the key to look it up by.
    pub fn of(type_: &Type) -> Self {
        match type_ {
            // Unknown numerics keep their identity, so an un-inferred integer literal
            // matches no impl rather than every impl.
            Type::Numeric(type_) => TypeKey::Numeric(*type_),
            Type::Str => TypeKey::Str,
            Type::Never => TypeKey::Never,
            Type::Slice(type_) => TypeKey::Slice(Box::new(TypeKey::of(type_.item()))),
            Type::Array(type_) => TypeKey::Array(Box::new(TypeKey::of(type_.item()))),
            Type::Tuple(type_) => TypeKey::Tuple(type_.fields().iter().map(TypeKey::of).collect()),
            Type::Enum(type_) => TypeKey::Enum(type_.enum_scope_path().clone()),
            Type::Struct(type_) => TypeKey::Struct(type_.struct_scope_path().clone()),
            Type::Fn(type_) => TypeKey::Fn {
                arguments: type_.arguments().iter().map(TypeKey::of).collect(),
                return_type: Box::new(TypeKey::of(type_.return_type())),
            },
            Type::Ref(type_) => {
                let target = Box::new(TypeKey::of(type_.target()));
                if type_.is_mutable() {
                    TypeKey::RefMut(target)
                } else {
                    TypeKey::Ref(target)
                }
            }
            Type::Pointer(type_) => TypeKey::Pointer {
                target: Box::new(TypeKey::of(type_.target())),
                is_mutable: type_.is_mutable(),
            },
            Type::Parameter(_) | Type::AssociatedType(_) | Type::Unknown(_) | Type::Infer => {
                TypeKey::Any
            }
        }
    }

    /// The key for the type behind a reference, for method lookup through auto-deref.
    pub fn referent(&self) -> Option<&TypeKey> {
        match self {
            TypeKey::Ref(target) | TypeKey::RefMut(target) => Some(target),
            _ => None,
        }
    }
}
