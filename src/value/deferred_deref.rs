//! Temporary deref hacks.

use {
    crate::{
        context::InterpreterContext,
        error::{Error, ErrorId, ErrorLevel, unsupported},
        type_::Type,
        value::{RefMutValue, RefValue, Value, ValueBox},
    },
    anyhow::bail,
    proc_macro2::Span,
    std::fmt::Debug,
    syn::spanned::Spanned,
};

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
        let mut source_lock = self.source.try_write(&span)?;
        if let Some(ref_) = source_lock.downcast_mut::<RefMutValue>() {
            let mut target = ref_.target_mut(&span)?;
            f(&mut target)
        } else if let Some(deferred) = source_lock.downcast_mut::<DeferredDeref>() {
            deferred.with_deref_mut(
                &span,
                for_assign,
                Box::new(|value: &mut Box<dyn Value>| {
                    let value = value
                        .downcast_mut::<RefMutValue>()
                        .expect("expected RefMut");
                    let mut target = value.target_mut(&span)?;
                    f(&mut target)
                })
                    as Box<dyn FnOnce(&mut Box<dyn Value>) -> anyhow::Result<R> + Send>,
            )
        } else if source_lock.is::<RefValue>() {
            if for_assign {
                Err(Error::new(
                    ErrorId::DerefMutFailed,
                    &span,
                    "cannot assign to a value behind a `&` reference",
                    "it's a `&` reference",
                    ErrorLevel::Detailed,
                )
                .into())
            } else {
                Err(Error::new(
                    ErrorId::DerefMutFailed,
                    &span,
                    "cannot mutate a value behind a `&` reference",
                    "it's a `&` reference",
                    ErrorLevel::Detailed,
                )
                .into())
            }
        } else {
            Err(unsupported(
                &span,
                "deref operator for non-reference type",
                ErrorLevel::Detailed,
            )
            .into())
        }
    }
}

impl Value for DeferredDeref {
    fn type_(&self) -> Type {
        Type::DeferredDeref {
            target: Box::new(self.source.type_().clone()),
        }
    }

    fn to_bytes(&self, _context: &InterpreterContext, span: &Span) -> anyhow::Result<Vec<u8>> {
        bail!(unsupported(
            span,
            "deferred deref byte representation",
            ErrorLevel::Detailed
        ));
    }

    fn display(&self) -> String {
        self.source.display().expect("failed to borrow for display")
    }
}
