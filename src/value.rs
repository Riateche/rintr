use {
    crate::{
        definitions::{EnumDefinition, FunctionDefinition},
        error::{Error, ErrorId},
        type_::Type,
    },
    parking_lot::{
        ArcRwLockReadGuard, ArcRwLockWriteGuard, RawRwLock, RwLock, RwLockReadGuard,
        RwLockWriteGuard,
    },
    std::{any::Any, fmt::Debug, sync::Arc},
    syn::spanned::Spanned,
};

pub trait Value: Any + Debug {
    fn type_(&self) -> Type;
    // TODO: replace with proper Display dispatch.
    fn display(&self) -> String;
}

impl dyn Value {
    pub fn downcast_ref<T: Value>(&self) -> Option<&T> {
        (self as &dyn Any).downcast_ref::<T>()
    }

    #[expect(dead_code)]
    pub fn downcast_mut<T: Value>(&mut self) -> Option<&mut T> {
        (self as &mut dyn Any).downcast_mut::<T>()
    }
}

/// Provides `Type` value corresponding to this type.
/// Useful in generic code.
/// Not implemented by types that can represent various `Type`s
/// (e.g. `EnumValue`).
pub(crate) trait TypeToConstRintrType {
    const RINTR_TYPE: Type;
}

impl Value for () {
    fn type_(&self) -> Type {
        Type::Unit
    }

    fn display(&self) -> String {
        "()".to_string()
    }
}
impl TypeToConstRintrType for () {
    const RINTR_TYPE: Type = Type::Unit;
}
impl TypeToConstRintrType for bool {
    const RINTR_TYPE: Type = Type::Bool;
}
impl TypeToConstRintrType for char {
    const RINTR_TYPE: Type = Type::Char;
}

impl TypeToConstRintrType for i8 {
    const RINTR_TYPE: Type = Type::I8;
}
impl TypeToConstRintrType for i16 {
    const RINTR_TYPE: Type = Type::I16;
}
impl TypeToConstRintrType for i32 {
    const RINTR_TYPE: Type = Type::I32;
}
impl TypeToConstRintrType for i64 {
    const RINTR_TYPE: Type = Type::I64;
}
impl TypeToConstRintrType for i128 {
    const RINTR_TYPE: Type = Type::I128;
}
impl TypeToConstRintrType for isize {
    const RINTR_TYPE: Type = Type::ISize;
}
impl TypeToConstRintrType for u8 {
    const RINTR_TYPE: Type = Type::U8;
}
impl TypeToConstRintrType for u16 {
    const RINTR_TYPE: Type = Type::U16;
}
impl TypeToConstRintrType for u32 {
    const RINTR_TYPE: Type = Type::U32;
}
impl TypeToConstRintrType for u64 {
    const RINTR_TYPE: Type = Type::U64;
}
impl TypeToConstRintrType for u128 {
    const RINTR_TYPE: Type = Type::U128;
}
impl TypeToConstRintrType for usize {
    const RINTR_TYPE: Type = Type::USize;
}
impl TypeToConstRintrType for f32 {
    const RINTR_TYPE: Type = Type::F32;
}
impl TypeToConstRintrType for f64 {
    const RINTR_TYPE: Type = Type::F64;
}

macro_rules! impl_primitive_value {
    ($type:ty) => {
        impl Value for $type {
            fn type_(&self) -> Type {
                Self::RINTR_TYPE
            }

            fn display(&self) -> String {
                self.to_string()
            }
        }
    };
}

impl_primitive_value!(bool);
impl_primitive_value!(char);
impl_primitive_value!(u8);
impl_primitive_value!(u16);
impl_primitive_value!(u32);
impl_primitive_value!(u64);
impl_primitive_value!(u128);
impl_primitive_value!(usize);
impl_primitive_value!(i8);
impl_primitive_value!(i16);
impl_primitive_value!(i32);
impl_primitive_value!(i64);
impl_primitive_value!(i128);
impl_primitive_value!(isize);
impl_primitive_value!(f32);
impl_primitive_value!(f64);

#[derive(Debug, Clone)]
pub struct EnumValue {
    pub type_: EnumDefinition,
    pub variant: String,
}

impl Value for EnumValue {
    fn type_(&self) -> Type {
        Type::Enum(self.type_.clone())
    }

    fn display(&self) -> String {
        self.variant.clone()
    }
}

#[derive(Debug, Clone)]
pub struct FnValue(pub FunctionDefinition);

impl Value for FnValue {
    fn type_(&self) -> Type {
        Type::Fn(Box::new(self.0.fn_type.clone()))
    }

    fn display(&self) -> String {
        self.0.ident().to_string()
    }
}

#[derive(Debug)]
pub struct ValueBox {
    type_: Type,
    value: Arc<RwLock<dyn Value>>,
}

#[derive(Debug, thiserror::Error)]
#[error("cannot borrow value as immutable because it is also borrowed as mutable")]
pub struct BorrowError;

impl BorrowError {
    pub fn with_span(self, span: &impl Spanned) -> Error {
        Error::single(
            ErrorId::BorrowFailed,
            span,
            "cannot borrow value as immutable because it is also borrowed as mutable".into(),
            "second borrow occurs here".into(),
        )
    }
}

#[derive(Debug, thiserror::Error)]
#[error("cannot borrow value as mutable more than once at a time")]
#[expect(dead_code)]
pub struct BorrowMutError;

impl ValueBox {
    pub fn new<T: Value>(value: T) -> Self {
        Self {
            type_: value.type_(),
            value: Arc::new(RwLock::new(value)),
        }
    }

    pub fn type_(&self) -> &Type {
        &self.type_
    }

    // It could be `impl Clone for ValueBox`, but let's keep a distinct name for clarity.
    pub fn clone_handle(&self) -> ValueBox {
        Self {
            type_: self.type_.clone(),
            value: Arc::clone(&self.value),
        }
    }

    pub fn display(&self) -> Result<String, BorrowError> {
        let value = self.value.try_read_recursive().ok_or(BorrowError)?;
        Ok(value.display())
    }

    pub fn borrow(&self) -> Result<RwLockReadGuard<'_, dyn Value>, BorrowError> {
        self.value.try_read_recursive().ok_or(BorrowError)
    }

    #[expect(dead_code)]
    pub fn borrow_mut(&self) -> Result<RwLockWriteGuard<'_, dyn Value>, BorrowError> {
        self.value.try_write().ok_or(BorrowError)
    }

    pub fn with<R>(
        &self,
        span: &impl Spanned,
        f: impl FnOnce(&dyn Value) -> R,
    ) -> Result<R, Error> {
        let value = self
            .value
            .try_read_recursive()
            .ok_or_else(|| BorrowError.with_span(span))?;
        Ok(f(&*value))
    }

    #[expect(dead_code)]
    pub fn with_mut<R>(
        &self,
        span: &impl Spanned,
        f: impl FnOnce(&mut dyn Value) -> R,
    ) -> Result<R, Error> {
        let mut value = self
            .value
            .try_write()
            .ok_or_else(|| BorrowError.with_span(span))?;
        Ok(f(&mut *value))
    }
}

#[derive(Debug)]
pub struct Ref {
    target: ArcRwLockReadGuard<RawRwLock, dyn Value>,
}

impl Ref {
    pub fn new(span: &impl Spanned, target: &ValueBox) -> Result<Self, Error> {
        let target = target
            .value
            .try_read_recursive_arc()
            .ok_or_else(|| BorrowError.with_span(span))?;
        Ok(Ref { target })
    }

    #[expect(dead_code)]
    pub fn target(&self) -> &dyn Value {
        &*self.target
    }

    pub fn deref_(&self) -> ValueBox {
        let rwlock = ArcRwLockReadGuard::rwlock(&self.target);
        ValueBox {
            type_: self.target.type_(),
            value: Arc::clone(rwlock),
        }
    }
}

impl Value for Ref {
    fn type_(&self) -> Type {
        Type::Ref {
            target: Box::new(self.target.type_()),
        }
    }

    fn display(&self) -> String {
        self.target.display()
    }
}

#[derive(Debug)]
pub struct RefMut {
    target: ArcRwLockWriteGuard<RawRwLock, dyn Value>,
}

impl RefMut {
    pub fn new(span: &impl Spanned, target: &ValueBox) -> Result<Self, Error> {
        let target = target
            .value
            .try_write_arc()
            .ok_or_else(|| BorrowError.with_span(span))?;
        Ok(RefMut { target })
    }

    #[expect(dead_code)]
    pub fn target(&self) -> &dyn Value {
        &*self.target
    }

    pub fn deref_(&self) -> ValueBox {
        let rwlock = ArcRwLockWriteGuard::rwlock(&self.target);
        ValueBox {
            type_: self.target.type_(),
            value: Arc::clone(rwlock),
        }
    }
}

impl Value for RefMut {
    fn type_(&self) -> Type {
        Type::RefMut {
            target: Box::new(self.target.type_()),
        }
    }

    fn display(&self) -> String {
        self.target.display()
    }
}
