//! Keys under which `impl` blocks are indexed.

use {
    crate::{
        definitions::TraitPath,
        scope_path::ScopePath,
        type_::{NumericType, Type},
    },
    serde::{Deserialize, Serialize},
    std::iter::once,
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
    /// the path alone identifies the enum, struct or union.
    Enum(ScopePath),
    Struct(ScopePath),
    Union(ScopePath),
    Fn {
        arguments: Vec<TypeKey>,
        return_type: Box<TypeKey>,
        is_unsafe: bool,
    },
    Ref(Box<TypeKey>),
    RefMut(Box<TypeKey>),
    Pointer {
        target: Box<TypeKey>,
        is_mutable: bool,
    },
    /// Generic arguments and associated type bindings are deliberately dropped --
    /// the trait's path alone identifies the trait object.
    Dyn(TraitPath),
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
            Type::Union(type_) => TypeKey::Union(type_.union_scope_path().clone()),
            Type::Fn(type_) => TypeKey::Fn {
                arguments: type_.arguments().iter().map(TypeKey::of).collect(),
                return_type: Box::new(TypeKey::of(type_.return_type())),
                is_unsafe: type_.is_unsafe(),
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
            Type::Dyn(type_) => TypeKey::Dyn(type_.trait_().trait_().trait_path().clone()),
            Type::Parameter(_)
            | Type::AssociatedType(_)
            | Type::Closure(_)
            | Type::Unknown(_)
            | Type::Infer => TypeKey::Any,
        }
    }

    /// Whether a type with this key and a type with the key `other` can be the same type
    /// once everything that is still open in either is filled in.
    ///
    /// This is for looking up a type that is not fully known: `Vec<_>` is found under the
    /// key of `Vec<T>`, `&_` under that of `&[T]`, and an unsuffixed integer literal under
    /// that of every integer type. Like the key itself, it only narrows candidates down:
    /// two different arrays of `u8` have the same key.
    pub fn may_unify(&self, other: &TypeKey) -> bool {
        match (self, other) {
            (TypeKey::Any, _) | (_, TypeKey::Any) => true,
            (TypeKey::Numeric(this), TypeKey::Numeric(other)) => {
                this == other
                    || (this.is_unknown_integer() || other.is_unknown_integer())
                        && (this.is_known_integer() || this.is_unknown_integer())
                        && (other.is_known_integer() || other.is_unknown_integer())
                    || (this.is_unknown_float() || other.is_unknown_float())
                        && (this.is_known_float() || this.is_unknown_float())
                        && (other.is_known_float() || other.is_unknown_float())
            }
            (TypeKey::Str, TypeKey::Str) | (TypeKey::Never, TypeKey::Never) => true,
            (TypeKey::Slice(this), TypeKey::Slice(other))
            | (TypeKey::Array(this), TypeKey::Array(other))
            | (TypeKey::Ref(this), TypeKey::Ref(other))
            | (TypeKey::RefMut(this), TypeKey::RefMut(other)) => this.may_unify(other),
            (TypeKey::Tuple(this), TypeKey::Tuple(other)) => {
                this.len() == other.len()
                    && this
                        .iter()
                        .zip(other)
                        .all(|(this, other)| this.may_unify(other))
            }
            (TypeKey::Enum(this), TypeKey::Enum(other))
            | (TypeKey::Struct(this), TypeKey::Struct(other))
            | (TypeKey::Union(this), TypeKey::Union(other)) => this == other,
            (
                TypeKey::Fn {
                    arguments: this_arguments,
                    return_type: this_return_type,
                    is_unsafe: this_is_unsafe,
                },
                TypeKey::Fn {
                    arguments: other_arguments,
                    return_type: other_return_type,
                    is_unsafe: other_is_unsafe,
                },
            ) => {
                this_is_unsafe == other_is_unsafe
                    && this_arguments.len() == other_arguments.len()
                    && this_arguments
                        .iter()
                        .zip(other_arguments)
                        .all(|(this, other)| this.may_unify(other))
                    && this_return_type.may_unify(other_return_type)
            }
            (
                TypeKey::Pointer {
                    target: this_target,
                    is_mutable: this_is_mutable,
                },
                TypeKey::Pointer {
                    target: other_target,
                    is_mutable: other_is_mutable,
                },
            ) => this_is_mutable == other_is_mutable && this_target.may_unify(other_target),
            (TypeKey::Dyn(this), TypeKey::Dyn(other)) => this == other,
            _ => false,
        }
    }

    /// The key for the type behind a reference, for method lookup through auto-deref.
    pub fn referent(&self) -> Option<&TypeKey> {
        match self {
            TypeKey::Ref(target) | TypeKey::RefMut(target) => Some(target),
            _ => None,
        }
    }

    /// This key and every more general form of it, most specific first.
    ///
    /// An impl is registered under the key of the type it is written for, so a generic
    /// position is already [`TypeKey::Any`] there: `impl<T> Index<I> for [T; N]` lands under
    /// `Array(Any)`, while a lookup for `[u32; 3]` builds `Array(Numeric(U32))`. Asking only
    /// for the exact key would never find it. A path or numeric key has nothing to erase, so
    /// it yields itself and [`TypeKey::Any`].
    ///
    /// Erasure goes one nesting level at a time from the inside out, so `Ref(Slice(Numeric))`
    /// also asks for `Ref(Slice(Any))` -- the key `impl<T> Trait for &[T]` is registered
    /// under -- before giving up on the inner type entirely.
    pub fn lookup_keys(&self) -> Vec<TypeKey> {
        // One past the nesting depth is the key itself, erasing nothing; zero is `Any`.
        let mut keys: Vec<TypeKey> = (0..=self.nesting_depth() + 1)
            .rev()
            .map(|depth| self.erased_below(depth))
            .collect();
        keys.dedup();
        keys
    }

    /// How deeply this key nests. A leaf is 0.
    fn nesting_depth(&self) -> usize {
        self.children()
            .map(|child| child.nesting_depth() + 1)
            .max()
            .unwrap_or(0)
    }

    /// This key with every sub-key nested `depth` levels or deeper replaced by
    /// [`TypeKey::Any`]. At depth 0 that is the key itself.
    fn erased_below(&self, depth: usize) -> TypeKey {
        let Some(depth) = depth.checked_sub(1) else {
            return TypeKey::Any;
        };
        match self {
            TypeKey::Slice(item) => TypeKey::Slice(Box::new(item.erased_below(depth))),
            TypeKey::Array(item) => TypeKey::Array(Box::new(item.erased_below(depth))),
            TypeKey::Tuple(fields) => {
                TypeKey::Tuple(fields.iter().map(|f| f.erased_below(depth)).collect())
            }
            TypeKey::Fn {
                arguments,
                return_type,
                is_unsafe,
            } => TypeKey::Fn {
                is_unsafe: *is_unsafe,
                arguments: arguments.iter().map(|a| a.erased_below(depth)).collect(),
                return_type: Box::new(return_type.erased_below(depth)),
            },
            TypeKey::Ref(target) => TypeKey::Ref(Box::new(target.erased_below(depth))),
            TypeKey::RefMut(target) => TypeKey::RefMut(Box::new(target.erased_below(depth))),
            TypeKey::Pointer { target, is_mutable } => TypeKey::Pointer {
                target: Box::new(target.erased_below(depth)),
                is_mutable: *is_mutable,
            },
            TypeKey::Any
            | TypeKey::Numeric(_)
            | TypeKey::Str
            | TypeKey::Never
            | TypeKey::Enum(_)
            | TypeKey::Struct(_)
            | TypeKey::Union(_)
            | TypeKey::Dyn(_) => self.clone(),
        }
    }

    fn children(&self) -> Box<dyn Iterator<Item = &TypeKey> + '_> {
        match self {
            TypeKey::Slice(item) | TypeKey::Array(item) => Box::new(once(&**item)),
            TypeKey::Tuple(fields) => Box::new(fields.iter()),
            TypeKey::Fn {
                arguments,
                return_type,
                is_unsafe: _,
            } => Box::new(arguments.iter().chain(once(&**return_type))),
            TypeKey::Ref(target) | TypeKey::RefMut(target) | TypeKey::Pointer { target, .. } => {
                Box::new(once(&**target))
            }
            TypeKey::Any
            | TypeKey::Numeric(_)
            | TypeKey::Str
            | TypeKey::Never
            | TypeKey::Enum(_)
            | TypeKey::Struct(_)
            | TypeKey::Union(_)
            | TypeKey::Dyn(_) => Box::new(std::iter::empty()),
        }
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::type_::{TupleType, UnknownType},
    };

    fn key(type_: &Type) -> TypeKey {
        TypeKey::of(type_)
    }

    #[test]
    fn open_positions_may_be_anything() {
        let unknown = Type::Unknown(UnknownType::new(0));
        assert!(key(&unknown).may_unify(&key(&Type::U8)));
        assert!(key(&Type::new_ref(unknown.clone())).may_unify(&key(&Type::new_ref(Type::Str))));
        assert!(
            !key(&Type::new_ref(unknown.clone())).may_unify(&key(&Type::new_ref_mut(Type::Str)))
        );
        assert!(!key(&Type::new_slice(unknown.clone())).may_unify(&key(&Type::Str)));

        let pair: Type = TupleType::new(vec![unknown.clone(), Type::BOOL]).into();
        let matching: Type = TupleType::new(vec![Type::U8, Type::BOOL]).into();
        let other: Type = TupleType::new(vec![Type::U8, Type::CHAR]).into();
        let triple: Type = TupleType::new(vec![Type::U8, Type::BOOL, Type::BOOL]).into();
        assert!(key(&pair).may_unify(&key(&matching)));
        assert!(!key(&pair).may_unify(&key(&other)));
        assert!(!key(&pair).may_unify(&key(&triple)));
    }

    #[test]
    fn a_literal_may_be_any_type_of_its_kind() {
        let integer = Type::Numeric(NumericType::UnknownInteger(UnknownType::new(0)));
        let other_integer = Type::Numeric(NumericType::UnknownInteger(UnknownType::new(1)));
        let float = Type::Numeric(NumericType::UnknownFloat(UnknownType::new(2)));
        assert!(key(&integer).may_unify(&key(&Type::U8)));
        assert!(key(&Type::I64).may_unify(&key(&integer)));
        assert!(key(&integer).may_unify(&key(&other_integer)));
        assert!(!key(&integer).may_unify(&key(&Type::F64)));
        assert!(!key(&integer).may_unify(&key(&Type::BOOL)));
        assert!(!key(&integer).may_unify(&key(&float)));
        assert!(key(&float).may_unify(&key(&Type::F32)));
        assert!(!key(&float).may_unify(&key(&Type::U8)));
        assert!(!key(&Type::U8).may_unify(&key(&Type::U16)));
    }
}
