//! Memoized results of the lazy stages.
//!
//! Resolving an item to its definition is lazy and re-entrant: parsing a struct resolves the
//! types of its fields, which resolves other items, which may lead back to the struct we
//! started from. The cache is what makes that terminate, and what turns a genuine cycle into
//! an error instead of a hang.
//!
//! Entries are keyed by data the item already carries -- its [`ScopePath`], which is unique
//! per item by construction -- so items themselves stay pure syntax plus position.

use {
    crate::{
        bail,
        error::{ErrorLevel, Result},
    },
    parking_lot::Mutex,
    std::{collections::HashMap, hash::Hash},
};

/// State of one cache entry.
///
/// Failures are deliberately not stored. Resolution runs twice on the error path -- once at
/// [`ErrorLevel::Minimal`], then again at `Detailed` to build the diagnostic -- so caching
/// the first failure would hand the second run an error with no details.
#[derive(Debug)]
enum Slot<T> {
    /// A parse is running further up the stack. `None` until that parse publishes a partial
    /// value; re-entering a `None` entry is a cycle.
    ///
    /// The context handle is not `Sync`, so a second observer of `InProgress` is always the
    /// same thread re-entering, never a concurrent resolution.
    InProgress(Option<T>),
    Done(T),
}

#[derive(Debug)]
pub struct DefinitionCache<K, V> {
    entries: Mutex<HashMap<K, Slot<V>>>,
}

impl<K, V> Default for DefinitionCache<K, V> {
    fn default() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }
}

impl<K: Eq + Hash + Clone, V: Clone> DefinitionCache<K, V> {
    /// Return the memoized definition for `key`, parsing it if this is the first request.
    ///
    /// `parse` runs with the cache unlocked, so it is free to resolve other items -- and to
    /// re-enter this cache for a different key.
    pub fn get_or_parse(
        &self,
        key: &K,
        error_level: ErrorLevel,
        describe: impl FnOnce() -> String,
        parse: impl FnOnce() -> Result<V>,
    ) -> Result<V> {
        {
            let mut entries = self.entries.lock();
            match entries.get(key) {
                Some(Slot::Done(value)) => return Ok(value.clone()),
                Some(Slot::InProgress(Some(partial))) => return Ok(partial.clone()),
                Some(Slot::InProgress(None)) => {
                    bail!(
                        error_level,
                        "cannot resolve {} because it depends on itself",
                        describe()
                    );
                }
                None => {
                    entries.insert(key.clone(), Slot::InProgress(None));
                }
            }
        }

        let result = parse();

        let mut entries = self.entries.lock();
        match &result {
            Ok(value) => {
                entries.insert(key.clone(), Slot::Done(value.clone()));
            }
            Err(_) => {
                // Leave no trace, so the next request retries and can produce a detailed error.
                entries.remove(key);
            }
        }
        result
    }

    /// Run `f` on the memoized definition for `key`, resolving it first if needed.
    ///
    /// Used to patch a definition in place after it has been built -- installing native
    /// implementations over `core`'s. `f` must not resolve anything: the cache stays locked
    /// while it runs.
    pub fn modify<R>(
        &self,
        key: &K,
        error_level: ErrorLevel,
        describe: impl FnOnce() -> String,
        parse: impl FnOnce() -> Result<V>,
        f: impl FnOnce(&mut V) -> Result<R>,
    ) -> Result<R> {
        self.get_or_parse(key, error_level, describe, parse)?;
        let mut entries = self.entries.lock();
        match entries.get_mut(key) {
            Some(Slot::Done(value)) => f(value),
            _ => bail!(error_level, "definition vanished from the cache"),
        }
    }
}
