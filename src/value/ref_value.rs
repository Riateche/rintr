use {
    crate::{
        context::InterpreterContext,
        error::{Error, ErrorLevel, unsupported},
        perwlock::{PerwLockError, PerwLockReadPermit, PerwLockWritePermit},
        type_::Type,
        value::{Value, ValueBox},
    },
    anyhow::bail,
    parking_lot::{ArcRwLockReadGuard, ArcRwLockWriteGuard, RawRwLock},
    proc_macro2::Span,
    std::fmt::Debug,
    syn::spanned::Spanned,
};

#[derive(Debug)]
pub struct RefValue {
    target_type: Type,
    target: PerwLockReadPermit<Box<dyn Value>>,
}

impl RefValue {
    pub fn new(span: &impl Spanned, target: &ValueBox) -> Result<Self, Error> {
        Ok(RefValue {
            target_type: target.type_().clone(),
            target: target.get_read_permit(span)?,
        })
    }

    pub fn target(
        &self,
        span: &impl Spanned,
    ) -> Result<ArcRwLockReadGuard<RawRwLock, Box<dyn Value>>, Error> {
        self.target.try_read().map_err(|err| err.with_span(span))
    }
}

impl Value for RefValue {
    fn type_(&self) -> Type {
        Type::Ref {
            target: Box::new(self.target_type.clone()),
        }
    }

    fn to_bytes(&self, _context: &InterpreterContext, span: &Span) -> anyhow::Result<Vec<u8>> {
        bail!(unsupported(
            span,
            "ref byte representation",
            ErrorLevel::Detailed
        ));
    }

    fn display(&self) -> String {
        match self.target.try_read() {
            Ok(target) => target.display(),
            Err(err) => match err {
                PerwLockError::Borrow(_) => "<borrowed>".into(),
                PerwLockError::BorrowAfterDrop => "<dropped>".into(),
            },
        }
    }
}

#[derive(Debug)]
pub struct RefMutValue {
    target_type: Type,
    target: PerwLockWritePermit<Box<dyn Value>>,
}

impl RefMutValue {
    pub fn new(span: &impl Spanned, target: &ValueBox) -> Result<Self, Error> {
        Ok(RefMutValue {
            target_type: target.type_().clone(),
            target: target.get_write_permit(span)?,
        })
    }

    // takes &mut to ensure single borrow per RefMut
    pub fn target_mut(
        &mut self,
        span: &impl Spanned,
    ) -> Result<ArcRwLockWriteGuard<RawRwLock, Box<dyn Value>>, Error> {
        self.target.try_write().map_err(|err| err.with_span(span))
    }
}

impl Value for RefMutValue {
    fn type_(&self) -> Type {
        Type::RefMut {
            target: Box::new(self.target_type.clone()),
        }
    }

    fn to_bytes(&self, _context: &InterpreterContext, span: &Span) -> anyhow::Result<Vec<u8>> {
        bail!(unsupported(
            span,
            "ref byte representation",
            ErrorLevel::Detailed
        ));
    }

    fn display(&self) -> String {
        match self.target.try_write() {
            Ok(target) => target.display(),
            Err(err) => match err {
                PerwLockError::Borrow(_) => "<borrowed>".into(),
                PerwLockError::BorrowAfterDrop => "<dropped>".into(),
            },
        }
    }
}
