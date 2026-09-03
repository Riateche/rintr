mod associated_type;
mod enum_;
mod function;
mod key;
mod numeric;
mod pointer;
mod ref_;
mod slice;
mod struct_;
mod tuple;

pub use self::{
    associated_type::UnresolvedAssociatedType,
    enum_::EnumType,
    function::FnType,
    key::TypeKey,
    numeric::{FloatType, IntegerType, NumericType},
    pointer::PointerType,
    ref_::RefType,
    slice::SliceType,
    struct_::StructType,
    tuple::TupleType,
};

use {
    crate::{
        Error, ErrorId, PackageId, bail,
        definitions::TypeParameter,
        error::{ErrorLevel, Result, unsupported},
        execution::MemoryRef,
        package_id::LANGUAGE_PRELUDE_PACKAGE_ID,
        scope_path::{ScopePath, ScopePathComponent},
        scopes::Definitions,
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{fmt, iter::FusedIterator, slice as std_slice},
    syn::Ident,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, From, Serialize, Deserialize)]
pub enum Type {
    Numeric(NumericType),
    Str,
    Never,
    Slice(SliceType),
    Tuple(TupleType),
    Enum(EnumType),
    Struct(StructType),
    Fn(FnType),
    Ref(RefType),
    Pointer(PointerType),
    GenericParameter(TypeParameter),
    // No type information provided.
    Infer,
    // Temporart type ID assigned during type inference.
    Unknown(UnknownType),
    #[expect(clippy::enum_variant_names)]
    AssociatedType(UnresolvedAssociatedType),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnknownType(u64);

impl UnknownType {
    pub fn new(id: u64) -> Self {
        Self(id)
    }

    pub fn id(self) -> u64 {
        self.0
    }
}

impl From<IntegerType> for Type {
    fn from(value: IntegerType) -> Self {
        Self::Numeric(value.into())
    }
}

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

    pub fn new_slice(item: Type) -> Type {
        Type::Slice(SliceType::new(item))
    }

    pub fn new_ref(target: Type) -> Type {
        Type::Ref(RefType::new(target, false))
    }

    /// The directly nested types, as at most two contiguous runs.
    ///
    /// Two slices rather than one because some types -- `fn(A, B) -> R` and
    /// `<T as Trait<A>>::Item` -- keep their children in separate places. Returning slices
    /// keeps [`Self::all_inner_types`] allocation-free.
    fn inner_type_slices(&self) -> (&[Type], &[Type]) {
        match self {
            Type::Numeric(_)
            | Type::Str
            | Type::Never
            | Type::GenericParameter(_)
            | Type::Infer
            | Type::Unknown(_) => (&[], &[]),
            Type::Slice(type_) => (std_slice::from_ref(type_.item()), &[]),
            Type::Tuple(type_) => (type_.fields(), &[]),
            Type::Enum(type_) => (type_.generics(), &[]),
            Type::Struct(type_) => (type_.generics(), &[]),
            Type::Fn(type_) => (type_.arguments(), std_slice::from_ref(type_.return_type())),
            Type::Ref(type_) => (std_slice::from_ref(type_.target()), &[]),
            Type::Pointer(type_) => (std_slice::from_ref(type_.target()), &[]),
            Type::AssociatedType(type_) => (
                std_slice::from_ref(type_.self_type()),
                type_.trait_().arguments(),
            ),
        }
    }

    /// This type and every type nested inside it, in unspecified order.
    pub fn all_inner_types(&self) -> AllInnerTypes<'_> {
        AllInnerTypes { stack: vec![self] }
    }

    pub fn type_scope_path(&self) -> Option<ScopePath> {
        match self {
            Type::Numeric(type_) => type_.type_scope_path(),
            Type::Enum(type_) => Some(type_.type_scope_path()),
            Type::Struct(type_) => Some(type_.type_scope_path()),
            Type::Str => Some(lang_type_scope("str")),
            Type::GenericParameter(_)
            | Type::Infer
            | Type::Unknown(_)
            | Type::AssociatedType(_)
            | Type::Never
            | Type::Tuple(_)
            | Type::Slice(_)
            | Type::Fn(_)
            | Type::Ref(_)
            | Type::Pointer(_) => None,
        }
    }

    pub fn owner_package(&self) -> &PackageId {
        match self {
            Type::Numeric(_)
            | Type::Tuple(_)
            | Type::Str
            | Type::Never
            | Type::Slice(_)
            | Type::Fn(_)
            | Type::Unknown(_)
            | Type::Infer => &LANGUAGE_PRELUDE_PACKAGE_ID,
            Type::Enum(type_) => type_.owner_package(),
            Type::Struct(type_) => type_.owner_package(),
            Type::Ref(type_) => type_.owner_package(),
            Type::Pointer(type_) => type_.owner_package(),
            Type::GenericParameter(param) => param.owner_package(),
            Type::AssociatedType(type_) => type_.owner_package(),
        }
    }

    pub fn has_type_params(&self) -> bool {
        self.all_inner_types().any(|type_| {
            matches!(
                type_,
                Type::GenericParameter(_)
                    | Type::AssociatedType(_)
                    | Type::Unknown(_)
                    | Type::Infer
            )
        })
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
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
            | Type::GenericParameter(_)
            | Type::Infer => self.clone(),
            Type::Slice(type_) => type_
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            Type::Tuple(type_) => type_
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            Type::Enum(type_) => type_
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            Type::Struct(type_) => type_
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            Type::Fn(type_) => type_
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            Type::Ref(type_) => type_
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            Type::Pointer(type_) => type_
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            // Resolving an associated type can replace it with an unrelated type, so this
            // one returns a `Type` rather than a same-shaped inner type.
            Type::AssociatedType(type_) => {
                type_.substitute_params(context, span, mapping, error_level)?
            }
        };
        Ok(output)
    }

    pub fn description_for_error(&self) -> String {
        match self {
            Type::Numeric(type_) => type_.description_for_error(),
            Type::Str => "primitive type `str`".into(),
            Type::Never => "primitive type `!`".into(),
            Type::Slice(type_) => type_.description_for_error(),
            Type::Tuple(type_) => type_.description_for_error(),
            Type::Enum(type_) => type_.description_for_error(),
            Type::Struct(type_) => type_.description_for_error(),
            Type::Fn(type_) => type_.description_for_error(),
            Type::Ref(type_) => type_.description_for_error(),
            Type::Pointer(type_) => type_.description_for_error(),
            Type::GenericParameter(param) => param.description_for_error(),
            Type::AssociatedType(type_) => type_.description_for_error(),
            Type::Unknown(_) | Type::Infer => "unknown type".into(),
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

    pub fn try_byte_size(&self, context: Definitions<'_>, span: &Span) -> Result<Option<usize>> {
        match self {
            Type::Numeric(type_) => Ok(Some(type_.try_byte_size()?)),
            Type::Str => Ok(None),
            Type::Never => Ok(Some(0)),
            Type::Slice(type_) => type_.try_byte_size(context, span),
            Type::Tuple(type_) => type_.try_byte_size(context, span),
            Type::Enum(type_) => type_.try_byte_size(context, span),
            Type::Struct(type_) => type_.try_byte_size(context, span),
            Type::Fn(type_) => Ok(type_.try_byte_size()),
            Type::Ref(type_) => type_.try_byte_size(context, span),
            Type::Pointer(type_) => type_.try_byte_size(context, span),
            Type::GenericParameter(_)
            | Type::AssociatedType(_)
            | Type::Unknown(_)
            | Type::Infer => Ok(None),
        }
    }

    pub fn byte_size(&self, context: Definitions<'_>, span: &Span) -> Result<usize> {
        self.try_byte_size(context, span)?.ok_or_else(|| {
            Error::new(
                ErrorId::UnsizedType,
                span,
                format!("{} has no known size", self.description_for_error()),
                "unsized type",
                ErrorLevel::Detailed,
            )
        })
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

    /// Whether this type still contains an inference variable.
    ///
    /// Unlike [`Self::has_unknowns`], a generic parameter does **not** count: a generic body
    /// is fully analysed while still mentioning its own parameters, which are substituted per
    /// call site. This is the invariant the executable representation requires -- inference
    /// variables belong to body analysis and must not outlive it.
    pub fn has_inference_variables(&self) -> bool {
        self.all_inner_types().any(|type_| match type_ {
            Type::Numeric(type_) => type_.is_unknown(),
            Type::Unknown(_) | Type::Infer => true,
            _ => false,
        })
    }

    pub fn has_unknowns(&self, known_params: &[TypeParameter]) -> bool {
        self.all_inner_types().any(|type_| match type_ {
            Type::Numeric(type_) => type_.is_unknown(),
            Type::Unknown(_) | Type::Infer => true,
            Type::GenericParameter(param) => !known_params.contains(param),
            _ => false,
        })
    }

    /// Returns `true` if the type is [`Never`].
    ///
    /// [`Never`]: Type::Never
    #[must_use]
    pub fn is_never(&self) -> bool {
        matches!(self, Self::Never)
    }

    /// Returns `true` if the type is a `&mut` reference.
    #[must_use]
    pub fn is_ref_mut(&self) -> bool {
        matches!(self, Self::Ref(type_) if type_.is_mutable())
    }

    /// Returns `true` if the type is a `&` or `&mut` reference.
    #[must_use]
    pub fn is_ref(&self) -> bool {
        matches!(self, Self::Ref(..))
    }

    pub fn as_ref_type(&self) -> Option<&RefType> {
        if let Self::Ref(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn ref_target(&self) -> Option<&Type> {
        Some(self.as_ref_type()?.target())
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

    /// Returns `true` if the type is [`Infer`].
    ///
    /// [`Infer`]: Type::Infer
    #[must_use]
    pub fn is_infer(&self) -> bool {
        matches!(self, Self::Infer)
    }

    pub fn display_value(
        &self,
        memory: &MemoryRef,
        context: Definitions<'_>,
        span: &Span,
    ) -> Result<String> {
        match self {
            Type::Numeric(type_) => type_.display_value(memory, context, span),
            Type::Str => bail!(unsupported(span, "str type", ErrorLevel::Detailed)),
            Type::Never => bail!(ErrorLevel::Detailed, "never type is unobtainable"),
            Type::Slice(type_) => type_.display_value(memory, context, span),
            Type::Tuple(type_) => type_.display_value(memory, context, span),
            Type::Enum(type_) => type_.display_value(memory, context, span),
            Type::Struct(type_) => type_.display_value(memory, context, span),
            Type::Fn(type_) => type_.display_value(memory, context, span),
            Type::Ref(type_) => type_.display_value(memory, context, span),
            Type::Pointer(type_) => type_.display_value(memory, context, span),
            Type::GenericParameter(_)
            | Type::Infer
            | Type::Unknown(_)
            | Type::AssociatedType(_) => {
                bail!(ErrorLevel::Detailed, "invalid runtime type: {:?}", self)
            }
        }
    }
}

/// Iterator over a type and all types nested inside it. See [`Type::all_inner_types`].
pub struct AllInnerTypes<'a> {
    stack: Vec<&'a Type>,
}

impl<'a> Iterator for AllInnerTypes<'a> {
    type Item = &'a Type;

    fn next(&mut self) -> Option<&'a Type> {
        let type_ = self.stack.pop()?;
        let (first, second) = type_.inner_type_slices();
        self.stack.extend(first.iter().chain(second));
        Some(type_)
    }
}

impl<'a> FusedIterator for AllInnerTypes<'a> {}

pub(crate) fn lang_type_scope(name: &str) -> ScopePath {
    ScopePath::new_package_root(LANGUAGE_PRELUDE_PACKAGE_ID.clone()).join(ScopePathComponent::Type(
        Ident::new(name, Span::call_site()),
    ))
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Numeric(type_) => write!(f, "{type_}"),
            Type::Str => write!(f, "str"),
            Type::Never => write!(f, "!"),
            Type::Slice(type_) => write!(f, "{type_}"),
            Type::Tuple(type_) => write!(f, "{type_}"),
            Type::Enum(type_) => write!(f, "{type_}"),
            Type::Struct(type_) => write!(f, "{type_}"),
            Type::Fn(type_) => write!(f, "{type_}"),
            Type::Ref(type_) => write!(f, "{type_}"),
            Type::Pointer(type_) => write!(f, "{type_}"),
            Type::GenericParameter(param) => write!(f, "{}", param.ident()),
            Type::AssociatedType(type_) => write!(f, "{type_}"),
            Type::Unknown(type_) => write!(f, "_unknown{}_", type_.id()),
            Type::Infer => write!(f, "_"),
        }
    }
}
