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
            } => TypeKey::Fn {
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
