use {
    crate::{
        definitions::{EnumDefinition, FunctionDefinition},
        error::{Error, ErrorId, unsupported},
        type_::Type,
    },
    parking_lot::{ArcRwLockReadGuard, ArcRwLockWriteGuard, RawRwLock, RwLock},
    std::{
        any::Any,
        fmt::Debug,
        sync::{
            Arc, Weak,
            atomic::{AtomicU64, Ordering},
        },
    },
    syn::spanned::Spanned,
};

pub trait Value: Any + Debug + Send + Sync {
    fn type_(&self) -> Type;

    // TODO: replace with proper Display dispatch.
    fn display(&self) -> String;
}

impl dyn Value {
    pub fn is<T: Value>(&self) -> bool {
        (self as &dyn Any).is::<T>()
    }

    pub fn downcast_ref<T: Value>(&self) -> Option<&T> {
        (self as &dyn Any).downcast_ref::<T>()
    }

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
        self.0.ident.to_string()
    }
}

struct ValueBorrows(AtomicU64);

impl ValueBorrows {
    fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    fn acquire_read(&self) -> bool {
        self.0
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |counter| {
                if counter == u64::MAX {
                    None
                } else {
                    Some(counter + 1)
                }
            })
            .is_ok()
    }

    fn release_read(&self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }

    fn acquire_write(&self) -> bool {
        self.0
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |counter| {
                if counter == 0 { Some(u64::MAX) } else { None }
            })
            .is_ok()
    }

    fn release_write(&self) {
        self.0.store(0, Ordering::SeqCst);
    }
}

pub struct ValueBox(Arc<ValueBoxInner>);

struct ValueBoxInner {
    type_: Type,
    borrows: ValueBorrows,
    value: Arc<RwLock<Box<dyn Value>>>,
}

impl Debug for ValueBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(guard) = self.0.value.try_read_recursive() {
            f.debug_tuple("ValueBox").field(&*guard).finish()
        } else {
            f.debug_struct("ValueBox")
                .field("type", &self.0.type_)
                .field("value", &"<locked>")
                .finish()
        }
    }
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
pub struct BorrowMutError;

impl BorrowMutError {
    pub fn with_span(self, span: &impl Spanned) -> Error {
        Error::single(
            ErrorId::BorrowFailed,
            span,
            "cannot borrow value as mutable more than once at a time".into(),
            "second borrow occurs here".into(),
        )
    }
}

#[derive(Debug, thiserror::Error)]
#[error("cannot borrow value because it was already dropped")]
pub struct BorrowAfterDropError;

impl BorrowAfterDropError {
    pub fn with_span(self, span: &impl Spanned) -> Error {
        Error::single(
            ErrorId::BorrowAfterDrop,
            span,
            "cannot borrow value because it was already dropped".into(),
            "borrow failed".into(),
        )
    }
}

impl ValueBox {
    pub fn new<T: Value>(value: T) -> Self {
        Self(Arc::new(ValueBoxInner {
            type_: value.type_(),
            borrows: ValueBorrows::new(),
            value: Arc::new(RwLock::new(Box::new(value))),
        }))
    }

    pub fn type_(&self) -> &Type {
        &self.0.type_
    }

    // It could be `impl Clone for ValueBox`, but let's keep a distinct name for clarity.
    pub fn clone_handle(&self) -> ValueBox {
        Self(Arc::clone(&self.0))
    }

    pub fn into_inner(self, span: &impl Spanned) -> Result<Box<dyn Value>, Error> {
        Arc::into_inner(self.0)
            .and_then(|v| Arc::into_inner(v.value))
            .map(|v| v.into_inner())
            .ok_or_else(|| {
                Error::single(
                    ErrorId::MoveFailed,
                    span,
                    "cannot move out the value because it is borrowed".into(),
                    "move occurs here".into(),
                )
            })
    }

    pub fn display(&self) -> Result<String, BorrowError> {
        let value = self.0.value.try_read_recursive().ok_or(BorrowError)?;
        Ok(value.display())
    }

    // pub fn borrow(&self) -> Result<RwLockReadGuard<'_, Box<dyn Value>>, BorrowError> {
    //     self.0.value.try_read_recursive().ok_or(BorrowError)
    // }

    // pub fn borrow_mut(&self) -> Result<RwLockWriteGuard<'_, Box<dyn Value>>, BorrowError> {
    //     self.0.value.try_write().ok_or(BorrowError)
    // }

    pub fn with<R>(
        &self,
        span: &impl Spanned,
        f: impl FnOnce(&dyn Value) -> R,
    ) -> Result<R, Error> {
        let value = self
            .0
            .value
            .try_read_recursive()
            .ok_or_else(|| BorrowError.with_span(span))?;
        Ok(f(&**value))
    }

    #[expect(dead_code)]
    pub fn with_mut<R>(
        &self,
        span: &impl Spanned,
        f: impl FnOnce(&mut dyn Value) -> R,
    ) -> Result<R, Error> {
        let mut value = self
            .0
            .value
            .try_write()
            .ok_or_else(|| BorrowError.with_span(span))?;
        Ok(f(&mut **value))
    }
}

#[derive(Debug)]
pub struct Ref {
    target_type: Type,
    target: Weak<ValueBoxInner>,
}

impl Drop for Ref {
    fn drop(&mut self) {
        if let Some(target) = self.target.upgrade() {
            target.borrows.release_read();
        }
    }
}

impl Ref {
    pub fn new(span: &impl Spanned, target: &ValueBox) -> Result<Self, Error> {
        if !target.0.borrows.acquire_read() {
            return Err(BorrowError.with_span(span));
        }
        Ok(Ref {
            target_type: target.0.type_.clone(),
            target: Arc::downgrade(&target.0),
        })
    }

    // takes &mut to ensure single borrow per Ref
    pub fn target(
        &mut self,
        span: &impl Spanned,
    ) -> Result<ArcRwLockReadGuard<RawRwLock, Box<dyn Value>>, Error> {
        let target = self
            .target
            .upgrade()
            .ok_or_else(|| BorrowAfterDropError.with_span(span))?;
        target
            .value
            .try_read_recursive_arc()
            .ok_or_else(|| BorrowError.with_span(span))
    }
}

impl Value for Ref {
    fn type_(&self) -> Type {
        Type::Ref {
            target: Box::new(self.target_type.clone()),
        }
    }

    fn display(&self) -> String {
        if let Some(target) = self.target.upgrade() {
            if let Some(value) = target.value.try_read_recursive() {
                value.display()
            } else {
                "<borrow error>".into()
            }
        } else {
            "<dropped>".into()
        }
    }
}

#[derive(Debug)]
pub struct RefMut {
    target_type: Type,
    target: Weak<ValueBoxInner>,
}

impl Drop for RefMut {
    fn drop(&mut self) {
        if let Some(target) = self.target.upgrade() {
            target.borrows.release_write();
        }
    }
}

impl RefMut {
    pub fn new(span: &impl Spanned, target: &ValueBox) -> Result<Self, Error> {
        if !target.0.borrows.acquire_write() {
            return Err(BorrowError.with_span(span));
        }
        Ok(RefMut {
            target_type: target.0.type_.clone(),
            target: Arc::downgrade(&target.0),
        })
    }

    // takes &mut to ensure single borrow per RefMut
    pub fn target_mut(
        &mut self,
        span: &impl Spanned,
    ) -> Result<ArcRwLockWriteGuard<RawRwLock, Box<dyn Value>>, Error> {
        let target = self
            .target
            .upgrade()
            .ok_or_else(|| BorrowAfterDropError.with_span(span))?;
        target
            .value
            .try_write_arc()
            .ok_or_else(|| BorrowMutError.with_span(span))
    }
}

impl Value for RefMut {
    fn type_(&self) -> Type {
        Type::RefMut {
            target: Box::new(self.target_type.clone()),
        }
    }

    fn display(&self) -> String {
        if let Some(target) = self.target.upgrade() {
            if let Some(value) = target.value.try_read_recursive() {
                value.display()
            } else {
                "<borrow error>".into()
            }
        } else {
            "<dropped>".into()
        }
    }
}

#[derive(Debug)]
pub struct DeferredDeref {
    source: ValueBox,
}

impl DeferredDeref {
    pub fn new(source: ValueBox) -> Self {
        Self { source }
    }

    pub fn with_deref_mut<R>(
        &mut self,
        span: &impl Spanned,
        for_assign: bool,
        f: impl FnOnce(&mut Box<dyn Value>) -> anyhow::Result<R> + Send,
    ) -> anyhow::Result<R> {
        let span = span.span();
        let mut source_ref = RefMut::new(&span, &self.source)?;
        let mut source_lock = source_ref.target_mut(&span)?;
        if let Some(ref_) = source_lock.downcast_mut::<RefMut>() {
            let mut target = ref_.target_mut(&span)?;
            f(&mut target)
        } else if let Some(deferred) = source_lock.downcast_mut::<DeferredDeref>() {
            deferred.with_deref_mut(
                &span,
                for_assign,
                Box::new(|value: &mut Box<dyn Value>| {
                    let value = value.downcast_mut::<RefMut>().expect("expected RefMut");
                    let mut target = value.target_mut(&span)?;
                    f(&mut target)
                })
                    as Box<dyn FnOnce(&mut Box<dyn Value>) -> anyhow::Result<R> + Send>,
            )
        } else if source_lock.is::<Ref>() {
            if for_assign {
                Err(Error::single(
                    ErrorId::DerefMutFailed,
                    &span,
                    "cannot assign to a value behind a `&` reference".into(),
                    "it's a `&` reference".into(),
                )
                .into())
            } else {
                Err(Error::single(
                    ErrorId::DerefMutFailed,
                    &span,
                    "cannot mutate a value behind a `&` reference".into(),
                    "it's a `&` reference".into(),
                )
                .into())
            }
        } else {
            Err(unsupported(&span, "deref operator for non-reference type").into())
        }
    }
}

impl Value for DeferredDeref {
    fn type_(&self) -> Type {
        Type::DeferredDeref {
            target: Box::new(self.source.type_().clone()),
        }
    }

    fn display(&self) -> String {
        self.source.display().expect("failed to borrow for display")
    }
}
