mod associated_type;
mod enum_;
mod function;
mod numeric;
mod struct_;
mod tuple;

pub use self::{
    associated_type::UnresolvedAssociatedType,
    enum_::EnumType,
    function::FnType,
    numeric::{FloatType, IntegerType, NumericType},
    struct_::StructType,
    tuple::TupleType,
};

use {
    crate::{
        PackageId, bail,
        context::InterpreterContext,
        definitions::TypeParameter,
        error::{ErrorLevel, Result, unsupported},
        package_id::LANGUAGE_PRELUDE_PACKAGE_ID,
        scope_path::{ScopePath, ScopePathComponent},
        value::Value,
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{fmt, sync::LazyLock},
    syn::Ident,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, From, Serialize, Deserialize)]
pub enum Type {
    Numeric(NumericType),
    Str,
    Never,
    #[from(ignore)]
    Slice {
        item: Box<Type>,
    },
    Tuple(TupleType),
    Enum(EnumType),
    Struct(StructType),
    Fn(Box<FnType>),
    #[from(ignore)]
    Ref {
        target: Box<Type>,
    },
    #[from(ignore)]
    RefMut {
        target: Box<Type>,
    },
    #[from(ignore)]
    DeferredDeref {
        target: Box<Type>,
    },
    GenericParameter(TypeParameter),
    Unknown(UnknownType),
    #[expect(clippy::enum_variant_names)]
    AssociatedType(Box<UnresolvedAssociatedType>),
}

impl From<FnType> for Type {
    fn from(value: FnType) -> Self {
        Self::Fn(Box::new(value))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnknownType(u64);

impl UnknownType {
    pub fn new(id: u64) -> Self {
        Self(id)
    }

    #[expect(dead_code)]
    pub fn id(self) -> u64 {
        self.0
    }
}

impl From<IntegerType> for Type {
    fn from(value: IntegerType) -> Self {
        Self::Numeric(value.into())
    }
}

impl From<UnresolvedAssociatedType> for Type {
    fn from(value: UnresolvedAssociatedType) -> Self {
        Self::AssociatedType(Box::new(value))
    }
}

pub static SEARCHABLE_PLACEHOLDER: LazyLock<Type> = LazyLock::new(|| {
    Type::GenericParameter(TypeParameter::new(
        LANGUAGE_PRELUDE_PACKAGE_ID.root_scope_path(),
        Ident::new("__", Span::call_site()),
        None,
    ))
});

impl Type {
    pub const UNIT: Type = Type::Tuple(TupleType::UNIT);
    pub const BOOL: Type = Type::Numeric(NumericType::Bool);
    pub const CHAR: Type = Type::Numeric(NumericType::Char);

    pub const I8: Type = Type::Numeric(NumericType::Integer(IntegerType::I8));
    pub const I16: Type = Type::Numeric(NumericType::Integer(IntegerType::I16));
    pub const I32: Type = Type::Numeric(NumericType::Integer(IntegerType::I32));
    pub const I64: Type = Type::Numeric(NumericType::Integer(IntegerType::I64));
    pub const I128: Type = Type::Numeric(NumericType::Integer(IntegerType::I128));
    pub const U8: Type = Type::Numeric(NumericType::Integer(IntegerType::U8));
    pub const U16: Type = Type::Numeric(NumericType::Integer(IntegerType::U16));
    pub const U32: Type = Type::Numeric(NumericType::Integer(IntegerType::U32));
    pub const U64: Type = Type::Numeric(NumericType::Integer(IntegerType::U64));
    pub const U128: Type = Type::Numeric(NumericType::Integer(IntegerType::U128));
    pub const ISIZE: Type = Type::Numeric(NumericType::Integer(IntegerType::ISize));
    pub const USIZE: Type = Type::Numeric(NumericType::Integer(IntegerType::USize));

    pub const F16: Type = Type::Numeric(NumericType::Float(FloatType::F16));
    pub const F32: Type = Type::Numeric(NumericType::Float(FloatType::F32));
    pub const F64: Type = Type::Numeric(NumericType::Float(FloatType::F64));
    pub const F128: Type = Type::Numeric(NumericType::Float(FloatType::F128));

    #[expect(dead_code)]
    pub fn new_ref(target: Type) -> Type {
        Type::Ref {
            target: Box::new(target),
        }
    }

    pub fn type_scope_path(&self) -> Option<ScopePath> {
        let scope = match self {
            Type::Enum(t) => t.enum_scope_path().clone(),
            Type::Struct(t) => t.struct_scope_path().clone(),
            Type::Numeric(type_) => match type_ {
                NumericType::Bool => lang_type_scope("bool"),
                NumericType::Char => lang_type_scope("char"),
                NumericType::Integer(type_) => match type_ {
                    IntegerType::I8 => lang_type_scope("i8"),
                    IntegerType::I16 => lang_type_scope("i16"),
                    IntegerType::I32 => lang_type_scope("i32"),
                    IntegerType::I64 => lang_type_scope("i64"),
                    IntegerType::I128 => lang_type_scope("i128"),
                    IntegerType::U8 => lang_type_scope("u8"),
                    IntegerType::U16 => lang_type_scope("u16"),
                    IntegerType::U32 => lang_type_scope("u32"),
                    IntegerType::U64 => lang_type_scope("u64"),
                    IntegerType::U128 => lang_type_scope("u128"),
                    IntegerType::ISize => lang_type_scope("isize"),
                    IntegerType::USize => lang_type_scope("usize"),
                },
                NumericType::Float(type_) => match type_ {
                    FloatType::F16 => lang_type_scope("f16"),
                    FloatType::F32 => lang_type_scope("f32"),
                    FloatType::F64 => lang_type_scope("f64"),
                    FloatType::F128 => lang_type_scope("f128"),
                },
                NumericType::UnknownInteger(_) | NumericType::UnknownFloat(_) => return None,
            },
            Type::Str => lang_type_scope("str"),
            Type::GenericParameter(_)
            | Type::Unknown(_)
            | Type::AssociatedType(_)
            | Type::Never
            | Type::Tuple(_)
            | Type::Slice { .. }
            | Type::Fn(_)
            | Type::Ref { .. }
            | Type::RefMut { .. }
            | Type::DeferredDeref { .. } => return None,
        };
        Some(scope)
    }

    pub fn owner_package(&self) -> &PackageId {
        match self {
            Type::Numeric(_)
            | Type::Tuple(_)
            | Type::Str
            | Type::Never
            | Type::Slice { .. }
            | Type::Fn(_)
            | Type::Unknown(_) => &LANGUAGE_PRELUDE_PACKAGE_ID,
            Type::Enum(t) => t.enum_scope_path().package_id(),
            Type::Struct(t) => t.struct_scope_path().package_id(),
            Type::Ref { target } | Type::RefMut { target } | Type::DeferredDeref { target } => {
                target.owner_package()
            }
            Type::GenericParameter(param) => param.declaration_scope_path().package_id(),
            Type::AssociatedType(type_) => type_.self_type().owner_package(),
        }
    }

    pub fn has_type_params(&self) -> bool {
        match self {
            Type::Numeric(_) | Type::Str | Type::Never => false,
            Type::Tuple(t) => t.has_type_params(),
            Type::Slice { item } => item.has_type_params(),
            Type::Enum(enum_type) => enum_type.generics().iter().any(|g| g.has_type_params()),
            Type::Struct(struct_type) => struct_type.generics().iter().any(|g| g.has_type_params()),
            Type::Fn(fn_type) => {
                fn_type.arguments().iter().any(|g| g.has_type_params())
                    || fn_type.return_type().has_type_params()
            }
            Type::Ref { target } => target.has_type_params(),
            Type::RefMut { target } => target.has_type_params(),
            Type::DeferredDeref { target } => target.has_type_params(),
            Type::GenericParameter(_) | Type::AssociatedType(_) | Type::Unknown(_) => true,
        }
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Type> {
        if let Some(new_type) = mapping.get(self) {
            return Ok(new_type.clone());
        }
        let output = match self {
            Type::Numeric(_)
            | Type::Str
            | Type::Never
            | Type::Unknown(_)
            | Type::GenericParameter(_) => self.clone(),
            Type::Slice { item } => Type::Slice {
                item: Box::new(item.substitute_params(context, span, mapping, error_level)?),
            },
            Type::Tuple(t) => {
                Type::Tuple(t.substitute_params(context, span, mapping, error_level)?)
            }
            Type::Enum(t) => Type::Enum(EnumType::new(
                t.enum_scope_path().clone(),
                t.generics()
                    .iter()
                    .map(|g| g.substitute_params(context, span, mapping, error_level))
                    .collect::<Result<Vec<_>>>()?,
            )),
            Type::Struct(t) => Type::Struct(StructType::new(
                t.struct_scope_path().clone(),
                t.generics()
                    .iter()
                    .map(|g| g.substitute_params(context, span, mapping, error_level))
                    .collect::<Result<Vec<_>>>()?,
            )),
            Type::Fn(fn_type) => Type::Fn(Box::new(fn_type.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?)),
            Type::Ref { target } => Type::Ref {
                target: Box::new(target.substitute_params(context, span, mapping, error_level)?),
            },
            Type::RefMut { target } => Type::RefMut {
                target: Box::new(target.substitute_params(context, span, mapping, error_level)?),
            },
            Type::DeferredDeref { target } => Type::DeferredDeref {
                target: Box::new(target.substitute_params(context, span, mapping, error_level)?),
            },
            Type::AssociatedType(type_) => {
                type_.substitute_params(context, span, mapping, error_level)?
            }
        };
        Ok(output)
    }

    pub fn to_searchable(&self) -> Type {
        match self {
            Type::Numeric(_) => self.clone(),
            Type::Str => Type::Str,
            Type::Never => Type::Never,
            Type::Tuple(t) => Type::Tuple(t.to_searchable()),
            Type::Slice { item } => Type::Slice {
                item: Box::new(item.to_searchable()),
            },
            Type::Enum(type_) => Type::Enum(type_.to_searchable()),
            Type::Struct(type_) => Type::Struct(type_.to_searchable()),
            Type::Fn(type_) => Type::Fn(Box::new(type_.to_searchable())),
            Type::Ref { target } => Type::Ref {
                target: Box::new(target.to_searchable()),
            },
            Type::RefMut { target } => Type::RefMut {
                target: Box::new(target.to_searchable()),
            },
            Type::DeferredDeref { target } => Type::DeferredDeref {
                target: Box::new(target.to_searchable()),
            },
            Type::GenericParameter(_) | Type::AssociatedType(_) | Type::Unknown(_) => {
                SEARCHABLE_PLACEHOLDER.clone()
            }
        }
    }

    pub fn is_equal_or_ref_to(&self, other: &Type) -> bool {
        if self == other {
            return true;
        }
        match self {
            Type::Ref { target } => &**target == other,
            Type::RefMut { target } => &**target == other,
            _ => false,
        }
    }

    pub fn description_for_error(&self) -> String {
        match self {
            Type::Numeric(type_) => match type_ {
                NumericType::Bool => "primitive type `bool`".into(),
                NumericType::Char => "primitive type `char`".into(),
                NumericType::Integer(type_) => match type_ {
                    IntegerType::I8 => "primitive type `i8`".into(),
                    IntegerType::I16 => "primitive type `i16`".into(),
                    IntegerType::I32 => "primitive type `i32`".into(),
                    IntegerType::I64 => "primitive type `i64`".into(),
                    IntegerType::I128 => "primitive type `i128`".into(),
                    IntegerType::U8 => "primitive type `u8`".into(),
                    IntegerType::U16 => "primitive type `u16`".into(),
                    IntegerType::U32 => "primitive type `u32`".into(),
                    IntegerType::U64 => "primitive type `u64`".into(),
                    IntegerType::U128 => "primitive type `u128`".into(),
                    IntegerType::ISize => "primitive type `isize`".into(),
                    IntegerType::USize => "primitive type `usize`".into(),
                },
                NumericType::Float(type_) => match type_ {
                    FloatType::F16 => "primitive type `f16`".into(),
                    FloatType::F32 => "primitive type `f32`".into(),
                    FloatType::F64 => "primitive type `f64`".into(),
                    FloatType::F128 => "primitive type `f128`".into(),
                },
                NumericType::UnknownInteger(_) => "unknown integer type".into(),
                NumericType::UnknownFloat(_) => "unknown float type".into(),
            },
            Type::Str => "primitive type `str`".into(),
            Type::Never => "primitive type `!`".into(),
            Type::Slice { item } => format!("type `[{}]`", item),
            Type::Tuple(t) => t.description_for_error(),
            Type::Enum(enum_type) => enum_type.description_for_error(),
            Type::Struct(struct_type) => struct_type.description_for_error(),
            Type::Fn(fn_type) => format!("type `{}`", fn_type),
            Type::Ref { target } => format!("type `&{}`", target),
            Type::RefMut { target } => format!("type `&mut {}`", target),
            Type::DeferredDeref { target } => format!("type `*{}`", target),
            Type::GenericParameter(param) => format!("type parameter `{}`", param.ident()),
            Type::AssociatedType(param) => format!("associated type `{}`", param),
            Type::Unknown(_) => "unknown type".into(),
        }
    }

    pub fn as_numeric(&self) -> Option<&NumericType> {
        if let Self::Numeric(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_tuple(&self) -> Option<&TupleType> {
        if let Self::Tuple(v) = self {
            Some(v)
        } else {
            None
        }
    }

    /// Returns `true` if the type is [`Tuple`].
    ///
    /// [`Tuple`]: Type::Tuple
    #[must_use]
    pub fn is_tuple(&self) -> bool {
        matches!(self, Self::Tuple(..))
    }

    pub fn byte_size(&self, context: &InterpreterContext, span: &Span) -> Result<Option<usize>> {
        match self {
            Type::Numeric(type_) => Ok(Some(type_.byte_size()?)),
            Type::Str => Ok(None),
            Type::Never => Ok(Some(0)),
            Type::Slice { .. } => Ok(None),
            Type::Tuple(type_) => type_.byte_size(context, span),
            Type::Enum(type_) => type_.byte_size(context, span),
            Type::Struct(type_) => type_.byte_size(context, span),
            Type::Fn(fn_type) => Ok(fn_type.byte_size()),
            Type::Ref { .. } => bail!(ErrorLevel::Detailed, "unsupported Ref byte repr"),
            Type::RefMut { .. } => bail!(ErrorLevel::Detailed, "unsupported RefMut byte repr"),
            Type::DeferredDeref { .. } => {
                bail!(ErrorLevel::Detailed, "unsupported DeferredDeref byte repr")
            }
            Type::GenericParameter(_) | Type::AssociatedType(_) | Type::Unknown(_) => Ok(None),
        }
    }

    pub fn value_from_bytes(
        &self,
        context: &InterpreterContext,
        span: &Span,
        bytes: &[u8],
    ) -> Result<Box<dyn Value>> {
        match self {
            Type::Numeric(type_) => type_.value_from_bytes(span, bytes),
            Type::Str => bail!(unsupported(span, "Str from bytes", ErrorLevel::Detailed)),
            Type::Never => bail!(unsupported(span, "Never from bytes", ErrorLevel::Detailed)),
            Type::Slice { item: _ } => {
                bail!(unsupported(span, "Slice from bytes", ErrorLevel::Detailed))
            }
            Type::Tuple(_type_) => {
                bail!(unsupported(span, "Tuple from bytes", ErrorLevel::Detailed))
            }
            Type::Enum(type_) => type_
                .value_from_bytes(context, span, bytes)
                .map(|v| Box::new(v) as Box<dyn Value>),
            Type::Struct(type_) => type_
                .value_from_bytes(context, span, bytes)
                .map(|v| Box::new(v) as Box<dyn Value>),
            Type::Fn(_type_) => bail!(unsupported(span, "Fn from bytes", ErrorLevel::Detailed)),
            Type::Ref { target: _ } => {
                bail!(unsupported(span, "Ref from bytes", ErrorLevel::Detailed))
            }
            Type::RefMut { target: _ } => {
                bail!(unsupported(span, "RefMut from bytes", ErrorLevel::Detailed))
            }
            Type::DeferredDeref { target: _ } => {
                bail!(unsupported(
                    span,
                    "DeferredDeref from bytes",
                    ErrorLevel::Detailed
                ))
            }
            Type::GenericParameter(_param) => {
                bail!(
                    ErrorLevel::Detailed,
                    "cannot convert bytes to type parameter"
                )
            }
            Type::AssociatedType(_param) => {
                bail!(
                    ErrorLevel::Detailed,
                    "cannot convert bytes to associated type"
                )
            }
            Type::Unknown(_param) => {
                bail!(ErrorLevel::Detailed, "cannot convert bytes to unknown type")
            }
        }
    }

    pub fn as_generic_parameter(&self) -> Option<&TypeParameter> {
        if let Self::GenericParameter(v) = self {
            Some(v)
        } else {
            None
        }
    }

    /// Returns `true` if the type is [`Unknown`].
    ///
    /// [`Unknown`]: Type::Unknown
    #[must_use]
    pub fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown(..))
    }

    pub fn has_unknowns(&self, known_params: &[TypeParameter]) -> bool {
        match self {
            Type::Numeric(type_) => type_.is_unknown(),
            Type::Str | Type::Never => false,
            Type::Slice { item } => item.has_unknowns(known_params),
            Type::Tuple(type_) => type_.fields().iter().any(|f| f.has_unknowns(known_params)),
            Type::Enum(type_) => type_
                .generics()
                .iter()
                .any(|f| f.has_unknowns(known_params)),
            Type::Struct(type_) => type_
                .generics()
                .iter()
                .any(|f| f.has_unknowns(known_params)),
            Type::Fn(fn_type) => {
                fn_type.return_type().has_unknowns(known_params)
                    || fn_type
                        .arguments()
                        .iter()
                        .any(|f| f.has_unknowns(known_params))
            }
            Type::Ref { target } | Type::RefMut { target } | Type::DeferredDeref { target } => {
                target.has_unknowns(known_params)
            }
            Type::GenericParameter(param) => !known_params.iter().any(|t| t == param),
            Type::Unknown(_) => true,
            Type::AssociatedType(type_) => {
                type_.self_type().has_unknowns(known_params)
                    || type_
                        .trait_()
                        .arguments()
                        .iter()
                        .any(|f| f.has_unknowns(known_params))
            }
        }
    }

    /// Returns `true` if the type is [`Never`].
    ///
    /// [`Never`]: Type::Never
    #[must_use]
    pub fn is_never(&self) -> bool {
        matches!(self, Self::Never)
    }

    /// Returns `true` if the type is [`RefMut`].
    ///
    /// [`RefMut`]: Type::RefMut
    #[must_use]
    pub fn is_ref_mut(&self) -> bool {
        matches!(self, Self::RefMut { .. })
    }

    /// Returns `true` if the type is [`GenericParameter`].
    ///
    /// [`GenericParameter`]: Type::GenericParameter
    #[must_use]
    pub fn is_generic_parameter(&self) -> bool {
        matches!(self, Self::GenericParameter(..))
    }

    pub fn as_fn(&self) -> Option<&FnType> {
        if let Self::Fn(v) = self {
            Some(v)
        } else {
            None
        }
    }
}

fn lang_type_scope(name: &str) -> ScopePath {
    ScopePath::new_package_root(LANGUAGE_PRELUDE_PACKAGE_ID.clone()).join(ScopePathComponent::Type(
        Ident::new(name, Span::call_site()),
    ))
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Tuple(t) => write!(f, "{t}"),
            Type::Enum(t) => write!(f, "{t}"),
            Type::Struct(t) => write!(f, "{t}"),
            Type::Fn(fn_type) => write!(f, "{fn_type}"),
            Type::Numeric(type_) => match type_ {
                NumericType::Bool => write!(f, "bool"),
                NumericType::Char => write!(f, "char"),
                NumericType::Integer(type_) => match type_ {
                    IntegerType::I8 => write!(f, "i8"),
                    IntegerType::I16 => write!(f, "i16"),
                    IntegerType::I32 => write!(f, "i32"),
                    IntegerType::I64 => write!(f, "i64"),
                    IntegerType::I128 => write!(f, "i128"),
                    IntegerType::U8 => write!(f, "u8"),
                    IntegerType::U16 => write!(f, "u16"),
                    IntegerType::U32 => write!(f, "u32"),
                    IntegerType::U64 => write!(f, "u64"),
                    IntegerType::U128 => write!(f, "u128"),
                    IntegerType::ISize => write!(f, "isize"),
                    IntegerType::USize => write!(f, "usize"),
                },
                NumericType::Float(type_) => match type_ {
                    FloatType::F16 => write!(f, "f16"),
                    FloatType::F32 => write!(f, "f32"),
                    FloatType::F64 => write!(f, "f64"),
                    FloatType::F128 => write!(f, "f128"),
                },
                NumericType::UnknownInteger(_) => write!(f, "_integer_"),
                NumericType::UnknownFloat(_) => write!(f, "_float_"),
            },
            Type::Str => write!(f, "str"),
            Type::Never => write!(f, "!"),
            Type::Slice { item } => write!(f, "[{item}]"),
            Type::Ref { target } => write!(f, "&{target}"),
            Type::RefMut { target } => write!(f, "&mut {target}"),
            // TODO: calculate actual type after dereferencing instead
            Type::DeferredDeref { target } => write!(f, "*{target}"),
            Type::GenericParameter(param) => write!(f, "{}", param.ident()),
            Type::AssociatedType(type_) => write!(f, "{}", type_),
            Type::Unknown(_) => write!(f, "_"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeHint {
    Exact(Type),
    Likely(Type),
    Infer,
}

impl TypeHint {
    pub fn map_type(&self, f: impl FnOnce(&Type) -> Option<Type>) -> TypeHint {
        match self {
            TypeHint::Exact(t) => match f(t) {
                Some(t) => TypeHint::Exact(t),
                None => TypeHint::Infer,
            },
            TypeHint::Likely(t) => match f(t) {
                Some(t) => TypeHint::Exact(t),
                None => TypeHint::Infer,
            },
            TypeHint::Infer => TypeHint::Infer,
        }
    }

    #[allow(dead_code)]
    pub fn as_type(&self) -> Option<&Type> {
        match self {
            TypeHint::Exact(t) => Some(t),
            TypeHint::Likely(t) => Some(t),
            TypeHint::Infer => None,
        }
    }
}
