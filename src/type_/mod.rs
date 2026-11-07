mod array;
mod associated_type;
mod closure;
mod dyn_;
mod enum_;
mod function;
mod key;
mod numeric;
mod parse;
mod pointer;
mod ref_;
mod slice;
mod struct_;
mod tuple;
mod type_parameter;
mod union_;

pub use self::{
    array::ArrayType,
    associated_type::UnresolvedAssociatedType,
    closure::ClosureType,
    dyn_::{AssociatedTypeKey, DynType},
    enum_::EnumType,
    function::FnType,
    key::TypeKey,
    numeric::{FloatType, IntegerType, IntegerValue, NumericType},
    parse::{syn_return_type_to_type, syn_type_to_type},
    pointer::PointerType,
    ref_::RefType,
    slice::SliceType,
    struct_::StructType,
    tuple::TupleType,
    type_parameter::TypeParameter,
    union_::UnionType,
};

use {
    crate::{
        Error, ErrorId, PackageId, bail,
        definitions::{ConstParameterValue, ParameterValue, SubstitutionContext},
        error::{Context, ErrorLevel, Result},
        execution::MemoryRef,
        layout::MemoryLayout,
        package_id::LANGUAGE_PRELUDE_PACKAGE_ID,
        packages::Definitions,
        scope_path::{ScopePath, ScopePathComponent},
        vtable::vtable_pointee_size,
        well_known::WELL_KNOWN,
    },
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{fmt, iter::FusedIterator, slice as std_slice, sync::Arc},
    syn::Ident,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, From, Serialize, Deserialize)]
pub enum Type {
    Numeric(NumericType),
    Str,
    Never,
    Slice(SliceType),
    Array(ArrayType),
    Tuple(TupleType),
    Enum(EnumType),
    Struct(StructType),
    Union(UnionType),
    Fn(FnType),
    Ref(RefType),
    Pointer(PointerType),
    Parameter(TypeParameter),
    Dyn(DynType),
    // No type information provided.
    Infer,
    // Temporart type ID assigned during type inference.
    Unknown(UnknownType),
    #[expect(clippy::enum_variant_names)]
    AssociatedType(UnresolvedAssociatedType),
    Closure(ClosureType),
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

    pub fn new_ref_mut(target: Type) -> Type {
        Type::Ref(RefType::new(target, true))
    }

    /// The directly nested types and const values, as a few contiguous runs.
    ///
    /// Several slices rather than one because some types -- `fn(A, B) -> R` and
    /// `<T as Trait<A>>::Item` -- keep their children in separate places. Returning slices
    /// keeps [`Self::all_inner_types`] allocation-free.
    ///
    /// The last run is for const values that are not carried as a [`ParameterValue`]: an
    /// array's length is a bare [`ConstParameterValue`], because a length can never be a
    /// type and pretending otherwise would make the type able to represent a state that
    /// cannot occur.
    fn inner_type_slices(&self) -> (&[ParameterValue], &[Type], &[Type], &[ConstParameterValue]) {
        match self {
            Type::Numeric(_)
            | Type::Str
            | Type::Closure(_)
            | Type::Never
            | Type::Parameter(_)
            | Type::Infer
            | Type::Unknown(_) => (&[], &[], &[], &[]),
            Type::Slice(type_) => (&[], std_slice::from_ref(type_.item()), &[], &[]),
            Type::Array(type_) => (
                &[],
                std_slice::from_ref(type_.item()),
                &[],
                std_slice::from_ref(type_.length()),
            ),
            Type::Tuple(type_) => (&[], type_.fields(), &[], &[]),
            Type::Enum(type_) => (type_.params(), &[], &[], &[]),
            Type::Struct(type_) => (type_.params(), &[], &[], &[]),
            Type::Union(type_) => (type_.params(), &[], &[], &[]),
            Type::Fn(type_) => (
                &[],
                type_.arguments(),
                std_slice::from_ref(type_.return_type()),
                &[],
            ),
            Type::Ref(type_) => (&[], std_slice::from_ref(type_.target()), &[], &[]),
            Type::Pointer(type_) => (&[], std_slice::from_ref(type_.target()), &[], &[]),
            Type::AssociatedType(type_) => (
                type_.trait_().params(),
                std_slice::from_ref(type_.self_type()),
                &[],
                &[],
            ),
            Type::Dyn(type_) => (type_.trait_().params(), type_.binding_values(), &[], &[]),
        }
    }

    /// This type and every type nested inside it, in unspecified order.
    pub fn all_inner_types(&self) -> AllInnerTypes<'_> {
        AllInnerTypes { stack: vec![self] }
    }

    /// Every const parameter value nested anywhere inside this type, in unspecified order.
    pub fn all_inner_const_params(&self) -> AllInnerConstParams<'_> {
        AllInnerConstParams {
            stack: vec![self],
            values: Vec::new(),
        }
    }

    pub fn type_scope_path(&self) -> Option<ScopePath> {
        match self {
            Type::Numeric(type_) => type_.type_scope_path(),
            Type::Enum(type_) => Some(type_.type_scope_path()),
            Type::Struct(type_) => Some(type_.type_scope_path()),
            Type::Union(type_) => Some(type_.type_scope_path()),
            Type::Closure(type_) => Some(type_.type_scope_path()),
            Type::Str => Some(lang_type_scope("str")),
            Type::Parameter(_)
            | Type::Infer
            | Type::Unknown(_)
            | Type::AssociatedType(_)
            | Type::Never
            | Type::Tuple(_)
            | Type::Slice(_)
            | Type::Array(_)
            | Type::Fn(_)
            | Type::Ref(_)
            | Type::Dyn(_)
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
            | Type::Array(_)
            | Type::Fn(_)
            | Type::Unknown(_)
            | Type::Infer => &LANGUAGE_PRELUDE_PACKAGE_ID,
            Type::Enum(type_) => type_.owner_package(),
            Type::Struct(type_) => type_.owner_package(),
            Type::Union(type_) => type_.owner_package(),
            Type::Ref(type_) => type_.owner_package(),
            Type::Pointer(type_) => type_.owner_package(),
            Type::Parameter(param) => param.owner_package(),
            Type::AssociatedType(type_) => type_.owner_package(),
            Type::Closure(type_) => type_.owner_package(),
            Type::Dyn(type_) => type_.owner_package(),
        }
    }

    pub fn has_params(&self) -> bool {
        self.all_inner_types().any(|type_| {
            matches!(
                type_,
                Type::Parameter(_) | Type::AssociatedType(_) | Type::Unknown(_) | Type::Infer
            )
        }) || self.all_inner_const_params().any(|value| {
            matches!(
                value,
                ConstParameterValue::Param(_)
                    | ConstParameterValue::Infer
                    | ConstParameterValue::Unknown(_)
            )
        })
    }

    pub fn has_real_params_or_associated_types(&self) -> bool {
        self.all_inner_types()
            .any(|type_| matches!(type_, Type::Parameter(_) | Type::AssociatedType(_)))
            || self
                .all_inner_const_params()
                .any(|value| matches!(value, ConstParameterValue::Param(_)))
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Type> {
        if let Some(new_type) = context.mapping.types().get(self) {
            return Ok(new_type.clone());
        }
        let output = match self {
            Type::Numeric(_)
            | Type::Str
            | Type::Never
            | Type::Unknown(_)
            | Type::Parameter(_)
            | Type::Infer => self.clone(),
            Type::Slice(type_) => type_.substitute_params(context)?.into(),
            Type::Array(type_) => type_.substitute_params(context)?.into(),
            Type::Tuple(type_) => type_.substitute_params(context)?.into(),
            Type::Enum(type_) => type_.substitute_params(context)?.into(),
            Type::Struct(type_) => type_.substitute_params(context)?.into(),
            Type::Union(type_) => type_.substitute_params(context)?.into(),
            Type::Fn(type_) => type_.substitute_params(context)?.into(),
            Type::Ref(type_) => type_.substitute_params(context)?.into(),
            Type::Pointer(type_) => type_.substitute_params(context)?.into(),
            // Resolving an associated type can replace it with an unrelated type, so this
            // one returns a `Type` rather than a same-shaped inner type.
            Type::AssociatedType(type_) => type_.substitute_params(context)?,
            Type::Closure(type_) => type_.substitute_params(context)?.into(),
            Type::Dyn(type_) => type_.substitute_params(context)?.into(),
        };
        Ok(output)
    }

    pub fn description_for_error(&self) -> String {
        match self {
            Type::Numeric(type_) => type_.description_for_error(),
            Type::Str => "primitive type `str`".into(),
            Type::Never => "primitive type `!`".into(),
            Type::Slice(type_) => type_.description_for_error(),
            Type::Array(type_) => type_.description_for_error(),
            Type::Tuple(type_) => type_.description_for_error(),
            Type::Enum(type_) => type_.description_for_error(),
            Type::Struct(type_) => type_.description_for_error(),
            Type::Union(type_) => type_.description_for_error(),
            Type::Fn(type_) => type_.description_for_error(),
            Type::Ref(type_) => type_.description_for_error(),
            Type::Pointer(type_) => type_.description_for_error(),
            Type::Parameter(param) => param.description_for_error(),
            Type::AssociatedType(type_) => type_.description_for_error(),
            Type::Closure(type_) => type_.description_for_error(),
            Type::Dyn(type_) => type_.description_for_error(),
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

    /// Target of a reference or pointer type.
    pub fn pointee(&self) -> Option<&Type> {
        match self {
            Type::Ref(type_) => Some(type_.target()),
            Type::Pointer(type_) => Some(type_.target()),
            _ => None,
        }
    }

    /// If `self` is `Box<T, A>`, returns `T`.
    ///
    /// `Box` is a lang item that the compiler dereferences and drops the contents of by
    /// itself, so it is recognized by path rather than by its impls.
    pub fn box_target(&self) -> Option<&Type> {
        let Type::Struct(struct_) = self else {
            return None;
        };
        if struct_.struct_scope_path() != &WELL_KNOWN.types.box_ {
            return None;
        }
        match struct_.params().first() {
            Some(ParameterValue::Type(target)) => Some(target),
            _ => None,
        }
    }

    /// Whether a reference or pointer to this type has to carry metadata beside the address.
    // TODO: structs can be unsized, too.
    pub fn is_unsized(&self) -> bool {
        matches!(self, Type::Slice(_) | Type::Str | Type::Dyn(_))
    }

    /// Returns `true` if the type is [`Tuple`].
    ///
    /// [`Tuple`]: Type::Tuple
    #[must_use]
    pub fn is_tuple(&self) -> bool {
        matches!(self, Self::Tuple(..))
    }

    pub fn try_byte_size(&self, context: Definitions<'_>) -> Result<Option<usize>> {
        self.try_memory_layout(context)
            .map(|v| v.and_then(|v| v.size))
    }

    pub fn byte_size(&self, context: Definitions<'_>) -> Result<usize> {
        self.try_byte_size(context)?.ok_or_else(|| {
            Error::new_spanless_with_secondary(
                ErrorId::UnsizedType,
                format!("{} has no known size", self.description_for_error()),
                "unsized type",
                ErrorLevel::Detailed,
            )
        })
    }

    #[allow(dead_code)]
    pub fn as_parameter(&self) -> Option<&TypeParameter> {
        if let Self::Parameter(v) = self {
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

    /// Whether this type *is* an inference variable, as opposed to merely containing one.
    pub fn is_inference_variable(&self) -> bool {
        match self {
            Type::Numeric(type_) => type_.is_unknown(),
            Type::Unknown(_) | Type::Infer => true,
            _ => false,
        }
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

    /// Whether some inference variable occurs in this type only inside associated types.
    ///
    /// Such a variable cannot be recovered by unifying the type with another one: a
    /// projection is not matched structurally. In `fn(&_) -> <_ as ToOwned>::Owned` the `&_`
    /// still reaches it; in `&<_ as SliceIndex<[T]>>::Output` nothing does.
    pub fn has_inference_variables_only_in_associated_types(&self) -> bool {
        let mut outside = Vec::new();
        let mut stack = vec![self];
        while let Some(type_) = stack.pop() {
            if type_.is_associated_type() {
                continue;
            }
            if type_.is_inference_variable() {
                outside.push(type_);
            }
            let (params, first, second, _consts) = type_.inner_type_slices();
            stack.extend(params.iter().filter_map(|param| param.as_type()));
            stack.extend(first.iter().chain(second));
        }
        self.all_inner_types()
            .filter(|type_| type_.is_associated_type())
            .flat_map(|type_| type_.all_inner_types())
            .any(|type_| type_.is_inference_variable() && !outside.contains(&type_))
    }

    pub fn has_unknowns(&self) -> bool {
        self.all_inner_types().any(|type_| match type_ {
            Type::Numeric(type_) => type_.is_unknown(),
            Type::Unknown(_) | Type::Infer => true,
            _ => false,
        }) || self
            .all_inner_const_params()
            .any(|value| value.has_unknowns())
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

    /// Returns `true` if the type is a `*const` or `*mut` pointer.
    #[must_use]
    pub fn is_pointer(&self) -> bool {
        matches!(self, Self::Pointer(..))
    }

    /// Returns `true` if the type is a `*mut` pointer.
    #[must_use]
    pub fn is_ptr_mut(&self) -> bool {
        matches!(self, Self::Pointer(type_) if type_.is_mutable())
    }

    /// Returns `true` if the type is [`GenericParameter`].
    ///
    /// [`GenericParameter`]: Type::GenericParameter
    #[must_use]
    pub fn is_parameter(&self) -> bool {
        matches!(self, Self::Parameter(..))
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

    pub fn display_value(&self, memory: &MemoryRef, context: Definitions<'_>) -> Result<String> {
        match self {
            Type::Numeric(type_) => type_.display_value(memory, context),
            Type::Str => Ok(str::from_utf8(&memory.load_bytes()?)
                .context(ErrorLevel::Detailed, "invalid UTF-8 in `str`")?
                .to_owned()),
            Type::Never => bail!(ErrorLevel::Detailed, "never type is unobtainable"),
            Type::Slice(type_) => type_.display_value(memory, context),
            Type::Array(type_) => {
                let layout = self.memory_layout(context)?;
                type_.display_value(&layout, memory, context)
            }
            Type::Tuple(type_) => {
                let layout = self.memory_layout(context)?;
                type_.display_value(&layout, memory, context)
            }
            Type::Enum(type_) => {
                let layout = self.memory_layout(context)?;
                type_.display_value(&layout, memory, context)
            }
            Type::Struct(type_) => {
                let layout = self.memory_layout(context)?;
                type_.display_value(&layout, memory, context)
            }
            Type::Union(type_) => type_.display_value(context),
            Type::Fn(type_) => type_.display_value(memory, context),
            Type::Ref(type_) => type_.display_value(memory, context),
            Type::Pointer(type_) => type_.display_value(memory, context),
            Type::Closure(type_) => type_.display_value(),
            Type::Dyn(type_) => type_.display_value(memory, context),
            Type::Parameter(_) | Type::Infer | Type::Unknown(_) | Type::AssociatedType(_) => {
                bail!(ErrorLevel::Detailed, "invalid runtime type: {:?}", self)
            }
        }
    }

    /// The layout of this type, or `None` if the type is not concrete.
    pub fn try_memory_layout(&self, context: Definitions<'_>) -> Result<Option<Arc<MemoryLayout>>> {
        context
            .instantiations
            .memory_layouts
            .get_or_compute(self, ErrorLevel::Detailed, || {
                Ok(MemoryLayout::compute(self, context)?.map(Arc::new))
            })
    }
    pub fn memory_layout(&self, context: Definitions<'_>) -> Result<Arc<MemoryLayout>> {
        self.try_memory_layout(context)?.ok_or_else(|| {
            Error::new_spanless_with_secondary(
                ErrorId::UnsizedType,
                format!("{} has no known size", self.description_for_error()),
                "unsized type",
                ErrorLevel::Detailed,
            )
        })
    }

    #[allow(dead_code)]
    pub fn as_array(&self) -> Option<&ArrayType> {
        if let Self::Array(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_pointer(&self) -> Option<&PointerType> {
        if let Self::Pointer(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_ref_type(&self) -> Option<&RefType> {
        if let Self::Ref(v) = self {
            Some(v)
        } else {
            None
        }
    }

    /// Returns `true` if the type is [`Closure`].
    ///
    /// [`Closure`]: Type::Closure
    #[must_use]
    pub fn is_closure(&self) -> bool {
        matches!(self, Self::Closure(..))
    }

    #[allow(dead_code)]
    pub fn as_struct(&self) -> Option<&StructType> {
        if let Self::Struct(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_closure(&self) -> Option<&ClosureType> {
        if let Self::Closure(v) = self {
            Some(v)
        } else {
            None
        }
    }

    #[must_use]
    pub fn is_associated_type(&self) -> bool {
        matches!(self, Self::AssociatedType(..))
    }

    #[must_use]
    pub fn is_dyn(&self) -> bool {
        matches!(self, Self::Dyn(..))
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
        let (params, first, second, _consts) = type_.inner_type_slices();
        for param in params {
            if let ParameterValue::Type(type_) = param {
                self.stack.push(type_);
            }
        }
        self.stack.extend(first.iter().chain(second));
        Some(type_)
    }
}

impl<'a> FusedIterator for AllInnerTypes<'a> {}

/// Iterator over every const parameter value nested inside a type.
/// See [`Type::all_inner_const_params`].
pub struct AllInnerConstParams<'a> {
    stack: Vec<&'a Type>,
    values: Vec<&'a ConstParameterValue>,
}

impl<'a> Iterator for AllInnerConstParams<'a> {
    type Item = &'a ConstParameterValue;

    fn next(&mut self) -> Option<&'a ConstParameterValue> {
        loop {
            if let Some(value) = self.values.pop() {
                return Some(value);
            }
            // Nothing buffered, so descend one type further and collect what it carries.
            let type_ = self.stack.pop()?;
            let (params, first, second, consts) = type_.inner_type_slices();
            for param in params {
                match param {
                    ParameterValue::Type(type_) => self.stack.push(type_),
                    ParameterValue::Const(value) => self.values.push(value),
                }
            }
            self.values.extend(consts);
            self.stack.extend(first.iter().chain(second));
        }
    }
}

impl<'a> FusedIterator for AllInnerConstParams<'a> {}

/// How wide a reference or pointer to `target` is: one word, plus one for a slice's length.
pub fn pointer_byte_size(target: &Type) -> usize {
    if target.is_unsized() {
        2 * size_of::<usize>()
    } else {
        size_of::<usize>()
    }
}

/// The place a reference or pointer designates: its memory, and the type of what lives there.
///
/// For a thin pointer, target size in memory comes from the statically known target type.
/// For a wide pointer (e.g. `&[T]` or `&dyn T`), it comes from the pointer's second part.
///
/// For a slice the pointee type is returned as `[T; n]` rather than `[T]`,
/// with `n` from the pointer's second word. Memory alone cannot carry the length
/// because it wouldn't work for slices with zero-sized items.
/// How many bytes the pointer in `memory` points at, from the pointer alone.
///
/// A wide pointer carries whatever its size depends on -- the element count for a slice,
/// the byte length for a `str` -- so nothing is read through the address and a pointer that
/// could not be followed still has a size. This is what `size_of_val` needs.
pub fn pointee_byte_size(
    memory: &MemoryRef,
    target: &Type,
    context: Definitions<'_>,
) -> Result<usize> {
    let word = size_of::<usize>();
    match target {
        Type::Slice(slice) => {
            let count = memory.slice(word..2 * word)?.load_value::<usize>()?;
            slice.byte_size_for_count(count, context)
        }
        // A `str`'s byte length is the length of its memory, with no element size to apply.
        Type::Str => memory.slice(word..2 * word)?.load_value::<usize>(),
        // A trait object's vtable records the size of the type it erased.
        Type::Dyn(_) => {
            let vtable = memory.slice(word..2 * word)?.load_value::<usize>()?;
            vtable_pointee_size(vtable, context)
        }
        _ => target.byte_size(context),
    }
}

pub fn load_pointee(
    memory: &MemoryRef,
    target: &Type,
    context: Definitions<'_>,
) -> Result<(MemoryRef, Type)> {
    let word = size_of::<usize>();
    // Sliced rather than loaded whole: `load_value::<usize>` wants exactly one word.
    let addr = memory.slice(..word)?.load_value::<usize>()?;
    let size = pointee_byte_size(memory, target, context)?;
    // An unsized pointee needs a sized stand-in to be a place. For a slice, following the
    // pointer yields the `[T; n]` whose length the pointer carried; for a trait object, the
    // concrete type its vtable recorded.
    let target = match target {
        Type::Slice(slice) => {
            let count = memory.slice(word..2 * word)?.load_value::<usize>()?;
            ArrayType::new(slice.item().clone(), ConstParameterValue::from_usize(count)).into()
        }
        Type::Dyn(_) => {
            let vtable = memory.slice(word..2 * word)?.load_value::<usize>()?;
            context.memory.vtable(vtable)?.concrete_type().clone()
        }
        target => target.clone(),
    };
    Ok((context.memory.load_ref(addr, size)?, target))
}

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
            Type::Array(type_) => write!(f, "{type_}"),
            Type::Tuple(type_) => write!(f, "{type_}"),
            Type::Enum(type_) => write!(f, "{type_}"),
            Type::Struct(type_) => write!(f, "{type_}"),
            Type::Union(type_) => write!(f, "{type_}"),
            Type::Fn(type_) => write!(f, "{type_}"),
            Type::Ref(type_) => write!(f, "{type_}"),
            Type::Pointer(type_) => write!(f, "{type_}"),
            Type::Parameter(param) => write!(f, "{}", param.ident()),
            Type::AssociatedType(type_) => write!(f, "{type_}"),
            Type::Closure(type_) => write!(f, "{type_}"),
            Type::Dyn(type_) => write!(f, "{type_}"),
            Type::Unknown(type_) => write!(f, "_unknown{}_", type_.id()),
            Type::Infer => write!(f, "_"),
        }
    }
}
