use {
    crate::{
        Error, ErrorId,
        error::ErrorLevel,
        perwlock::{
            PerwLock, PerwLockError, PerwLockReadGuard, PerwLockReadPermit, PerwLockWriteGuard,
            PerwLockWritePermit,
        },
        type_::Type,
        value::{TupleValue, Value},
    },
    std::{fmt::Debug, sync::Arc},
    syn::spanned::Spanned,
};

pub struct ValueBox(Arc<ValueBoxInner>);

struct ValueBoxInner {
    type_: Type,
    value: PerwLock<Box<dyn Value>>,
}

impl Debug for ValueBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Ok(guard) = self.0.value.try_read() {
            f.debug_tuple("ValueBox").field(&*guard).finish()
        } else {
            f.debug_struct("ValueBox")
                .field("type", &self.0.type_)
                .field("value", &"<locked>")
                .finish()
        }
    }
}

impl ValueBox {
    pub fn from_boxed(value: Box<dyn Value>) -> Self {
        Self(Arc::new(ValueBoxInner {
            type_: value.type_(),
            value: PerwLock::new(value),
        }))
    }

    pub fn new<T: Value>(value: T) -> Self {
        Self::from_boxed(Box::new(value))
    }

    pub fn unit() -> Self {
        Self::new(TupleValue::UNIT)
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
            .and_then(|v| v.value.into_inner())
            .ok_or_else(|| {
                Error::new(
                    ErrorId::MoveFailed,
                    span,
                    "cannot move out the value because it is borrowed",
                    "move occurs here",
                    ErrorLevel::Detailed,
                )
            })
    }

    pub fn display(&self) -> Result<String, PerwLockError> {
        let value = self.0.value.try_read()?;
        Ok(value.display())
    }

    pub fn try_read(
        &self,
        span: &impl Spanned,
    ) -> Result<PerwLockReadGuard<'_, Box<dyn Value>>, Error> {
        self.0.value.try_read().map_err(|err| err.with_span(span))
    }

    pub fn try_write(
        &self,
        span: &impl Spanned,
    ) -> Result<PerwLockWriteGuard<'_, Box<dyn Value>>, Error> {
        self.0.value.try_write().map_err(|err| err.with_span(span))
    }

    pub fn get_read_permit(
        &self,
        span: &impl Spanned,
    ) -> Result<PerwLockReadPermit<Box<dyn Value>>, Error> {
        self.0
            .value
            .get_read_permit()
            .map_err(|err| err.with_span(span))
    }

    pub fn get_write_permit(
        &self,
        span: &impl Spanned,
    ) -> Result<PerwLockWritePermit<Box<dyn Value>>, Error> {
        self.0
            .value
            .get_write_permit()
            .map_err(|err| err.with_span(span))
    }

    pub fn with<R>(
        &self,
        span: &impl Spanned,
        f: impl FnOnce(&dyn Value) -> R,
    ) -> Result<R, Error> {
        let value = self.0.value.try_read().map_err(|err| err.with_span(span))?;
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
            .map_err(|err| err.with_span(span))?;
        Ok(f(&mut **value))
    }
}
