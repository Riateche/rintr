#[cfg(test)]
mod tests;

use {
    crate::{Error, ErrorId, error::ErrorLevel},
    parking_lot::{
        ArcRwLockReadGuard, ArcRwLockWriteGuard, RawRwLock, RwLock, RwLockReadGuard,
        RwLockWriteGuard,
    },
    std::{
        ops::{Deref, DerefMut},
        sync::{
            Arc, Weak,
            atomic::{AtomicU64, Ordering},
        },
    },
    syn::spanned::Spanned,
    tracing::{error, warn},
};

#[derive(Debug)]
struct PermitCounter(AtomicU64);

impl PermitCounter {
    fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    fn acquire_read(&self) -> Result<(), BorrowError> {
        self.0
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |counter| {
                if counter == u64::MAX {
                    // There is a write permit.
                    None
                } else {
                    // There are no permits or only read permits.
                    Some(counter + 1)
                }
            })
            .map(|_| ())
            .map_err(|_| BorrowError::RefAfterMut)
    }

    fn release_read(&self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }

    fn acquire_write(&self) -> Result<(), BorrowError> {
        // If counter is not zero, there is already a read or write permit.
        match self
            .0
            .compare_exchange(0, u64::MAX, Ordering::SeqCst, Ordering::SeqCst)
        {
            Ok(_) => Ok(()),
            Err(previous_value) if previous_value == u64::MAX => Err(BorrowError::MutAfterMut),
            Err(_other) => Err(BorrowError::MutAfterRef),
        }
    }

    fn release_write(&self) {
        self.0.store(0, Ordering::SeqCst);
    }
}

#[derive(Debug)]
struct PerwLockInner<T> {
    /// Counter value is either the number of read permits or `u64::MAX` if there is a write permit.
    counter: PermitCounter,
    value: Arc<RwLock<T>>,
}

/// A read-write lock with advisory permits.
///
/// `PerwLock` allows either borrowing the data for reading multiple times or
/// borrowing it for writing once, following Rust's borrow checking rules.
/// In addition to the usual `RwLock` synchronization, `PerwLock` implements
/// advisory permits that allow the caller to reserve the right to read or
/// write the data at a later time without holding a guard on the `RwLock` itself.
/// These permits do not override `RwLock`'s guard semantics, but instead act
/// as an extra layer of protection.
///
/// Permits have a few key differences from lock guards. First, they are `Send` and `Sync`,
/// while `RwLock` guards are not `Send`. Second, unlike `Arc`-based owned `RwLock` guards,
/// `PerwLock`'s permits only contain a weak reference to the lock data. The ownership
/// of the data is only shared between the `PerwLock` value and the active guards.
#[derive(Debug)]
pub struct PerwLock<T>(Arc<PerwLockInner<T>>);

impl<T> PerwLock<T> {
    /// Create a new `PerwLock`.
    pub fn new(value: T) -> Self {
        Self(Arc::new(PerwLockInner {
            counter: PermitCounter::new(),
            value: Arc::new(RwLock::new(value)),
        }))
    }

    /// Try to lock the data for reading without acquiring a separate permit value.
    ///
    /// This function will try to acquire a read permit internally and return a guard
    /// that is holding both the permit and the unlocked inner value.
    ///
    /// This will fail if a write permit exists at the same time
    /// (either a `PerwLockWriteGuard` or a `PerwLockWritePermit`).
    pub fn try_read(&self) -> Result<PerwLockReadGuard<'_, T>, PerwLockError> {
        self.0.counter.acquire_read()?;
        if let Some(guard) = self.0.value.try_read_recursive() {
            Ok(PerwLockReadGuard {
                counter: &self.0.counter,
                guard,
            })
        } else {
            error!("permit-guaranteed read borrow failed");
            self.0.counter.release_read();
            Err(BorrowError::RefAfterMut.into())
        }
    }

    /// Get a new read permit that allows accessing the data at a later point in time.
    ///
    /// This will fail if a write permit exists at the same time
    /// (either a `PerwLockWriteGuard` or a `PerwLockWritePermit`).
    pub fn get_read_permit(&self) -> Result<PerwLockReadPermit<T>, PerwLockError> {
        self.0.counter.acquire_read()?;
        Ok(PerwLockReadPermit(Arc::downgrade(&self.0)))
    }

    /// Try to lock the data for writing without acquiring a separate permit value.
    ///
    /// This function will try to acquire a write permit internally and return a guard
    /// that is holding both the permit and the unlocked inner value.
    ///
    /// This will fail if any other permit exists at the same time
    /// (any of `PerwLockReadGuard`, `PerwLockWriteGuard`, `PerwLockReadPermit`, `PerwLockWritePermit`).
    pub fn try_write(&self) -> Result<PerwLockWriteGuard<'_, T>, PerwLockError> {
        self.0.counter.acquire_write()?;
        if let Some(guard) = self.0.value.try_write() {
            Ok(PerwLockWriteGuard {
                counter: &self.0.counter,
                guard,
            })
        } else {
            error!("permit-guaranteed read borrow failed");
            self.0.counter.release_write();
            Err(BorrowError::MutAfterMut.into())
        }
    }

    /// Get a new write permit that allows accessing the data at a later point in time.
    ///
    /// This will fail if any other permit exists at the same time
    /// (any of `PerwLockReadGuard`, `PerwLockWriteGuard`, `PerwLockReadPermit`, `PerwLockWritePermit`).
    pub fn get_write_permit(&self) -> Result<PerwLockWritePermit<T>, PerwLockError> {
        self.0.counter.acquire_write()?;
        Ok(PerwLockWritePermit(Arc::downgrade(&self.0)))
    }

    /// Destroy the `PerwLock` and return the inner value.
    ///
    /// This will fail if a guard exists at the same time
    /// (`ArcRwLockReadGuard` or `ArcRwLockWriteGuard`). Note that existing permit objects
    /// (`PerwLockReadPermit` or `PerwLockWritePermit`) do not cause `into_inner()` to fail.
    pub fn into_inner(self) -> Option<T> {
        Arc::into_inner(self.0)
            .and_then(|v| Arc::into_inner(v.value))
            .map(|v| v.into_inner())
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum BorrowError {
    #[error("cannot borrow value as immutable because it is also borrowed as mutable")]
    RefAfterMut,
    #[error("cannot borrow value as mutable because it is also borrowed as immutable")]
    MutAfterRef,
    #[error("cannot borrow value as mutable more than once at a time")]
    MutAfterMut,
}

impl BorrowError {
    /// Takes no [`ErrorLevel`] on purpose: a failed borrow always aborts execution and is
    /// always reported, so there is no caller that would ask for anything but
    /// [`ErrorLevel::Detailed`]. Threading a level through the ~80 `try_read`/`try_write`
    /// call sites would buy nothing.
    pub fn with_span(self, span: &impl Spanned) -> Error {
        Error::new(
            ErrorId::BorrowFailed,
            span,
            self.to_string(),
            "second borrow occurs here",
            ErrorLevel::Detailed,
        )
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum PerwLockError {
    #[error(transparent)]
    Borrow(#[from] BorrowError),
    #[error("cannot borrow value because it was already dropped")]
    BorrowAfterDrop,
}

impl PerwLockError {
    pub fn with_span(self, span: &impl Spanned) -> Error {
        match self {
            PerwLockError::Borrow(e) => e.with_span(span),
            PerwLockError::BorrowAfterDrop => Error::new(
                ErrorId::BorrowAfterDrop,
                span,
                "cannot borrow value because it was already dropped",
                "borrow failed",
                ErrorLevel::Detailed,
            ),
        }
    }
}

/// A permit that reserves the right to read a value from `PerwLock`.
///
/// The permit doesn't prevent the value from being dropped, but it prevents
/// creating any write permits.
#[derive(Debug)]
pub struct PerwLockReadPermit<T>(Weak<PerwLockInner<T>>);

impl<T> PerwLockReadPermit<T> {
    /// Lock the value for reading.
    ///
    /// This will fail if the lock has already been destroyed (by dropping it or by calling
    /// [`PerwLock::into_inner`]).
    ///
    /// The returned `ArcRwLockReadGuard` does not have a lifetime parameter and can be
    /// retained indefinitely. While an `ArcRwLockReadGuard` exists, the value will not be
    /// dropped, even if the corresponding `PerwLock` is dropped.
    pub fn try_read(&self) -> Result<ArcRwLockReadGuard<RawRwLock, T>, PerwLockError> {
        let inner = self.0.upgrade().ok_or(PerwLockError::BorrowAfterDrop)?;
        inner.value.try_read_recursive_arc().ok_or_else(|| {
            error!("permit-guaranteed read borrow failed");
            BorrowError::RefAfterMut.into()
        })
    }
}

impl<T> Drop for PerwLockReadPermit<T> {
    fn drop(&mut self) {
        if let Some(inner) = self.0.upgrade() {
            inner.counter.release_read();
        } else {
            warn!("PerwLock dropped before its write permit");
        }
    }
}

/// A permit that reserves the right to write a value from `PerwLock`.
///
/// The permit doesn't prevent the value from being dropped, but it prevents
/// creating any read or write permits.
#[derive(Debug)]
pub struct PerwLockWritePermit<T>(Weak<PerwLockInner<T>>);

impl<T> PerwLockWritePermit<T> {
    /// Lock the value for writing.
    ///
    /// This will fail if the lock has already been destroyed (by dropping it or by calling
    /// [`PerwLock::into_inner`]) or if an `ArcRwLockWriteGuard` returned by the previous call
    /// of this method still exists.
    ///
    /// The returned `ArcRwLockWriteGuard` does not have a lifetime parameter and can be
    /// retained indefinitely. While an `ArcRwLockWriteGuard` exists, the value will not be
    /// dropped, even if the corresponding `PerwLock` is dropped.
    pub fn try_write(&self) -> Result<ArcRwLockWriteGuard<RawRwLock, T>, PerwLockError> {
        let inner = self.0.upgrade().ok_or(PerwLockError::BorrowAfterDrop)?;
        inner.value.try_write_arc().ok_or_else(|| {
            error!("permit-guaranteed write borrow failed");
            BorrowError::MutAfterMut.into()
        })
    }
}

impl<T> Drop for PerwLockWritePermit<T> {
    fn drop(&mut self) {
        if let Some(inner) = self.0.upgrade() {
            inner.counter.release_write();
        } else {
            warn!("PerwLock dropped before its write permit");
        }
    }
}

/// A read-only guard for the data in a `PerwLock`.
pub struct PerwLockReadGuard<'a, T> {
    counter: &'a PermitCounter,
    guard: RwLockReadGuard<'a, T>,
}

impl<'a, T> Drop for PerwLockReadGuard<'a, T> {
    fn drop(&mut self) {
        self.counter.release_read();
    }
}

impl<'a, T> Deref for PerwLockReadGuard<'a, T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.guard
    }
}

/// A read-write guard for the data in a `PerwLock`.
pub struct PerwLockWriteGuard<'a, T> {
    counter: &'a PermitCounter,
    guard: RwLockWriteGuard<'a, T>,
}

impl<'a, T> Drop for PerwLockWriteGuard<'a, T> {
    fn drop(&mut self) {
        self.counter.release_write();
    }
}

impl<'a, T> Deref for PerwLockWriteGuard<'a, T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.guard
    }
}

impl<'a, T> DerefMut for PerwLockWriteGuard<'a, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.guard
    }
}
