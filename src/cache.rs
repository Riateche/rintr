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
        Context, bail,
        error::{Error, ErrorLevel, Result},
    },
    hashbrown::{HashMap, hash_map},
    indexmap::Equivalent,
    parking_lot::RwLock,
    std::{
        cell::Cell,
        hash::Hash,
        thread::{self, ThreadId},
    },
};

/// State of one cache entry.
///
/// Failures are deliberately not stored. Resolution runs twice on the error path -- once at
/// [`ErrorLevel::Minimal`], then again at `Detailed` to build the diagnostic -- so caching
/// the first failure would hand the second run an error with no details.
#[derive(Debug)]
struct Slot<T> {
    /// The finished value, once any parse has produced one.
    done: Option<T>,
    /// Parses running further up the stack of one or more threads, each with the partial it has
    /// published so far: `None` until that parse publishes a partial value. A thread
    /// re-entering its own `None` entry is a cycle.
    ///
    /// Each thread sees only its own partial. Another thread finding the entry in progress
    /// starts a partial of its own rather than waiting: waiting could deadlock -- one thread
    /// resolving A then B while another resolves B then A -- and treating it as re-entry
    /// would report a cycle that does not exist. The first partial to finish sets `done`; the
    /// others carry on with their own partial value, which their partial reads back.
    partials_per_thread: Vec<(ThreadId, Option<T>)>,
}

impl<T> Slot<T> {
    fn done(value: T) -> Self {
        Self {
            done: Some(value),
            partials_per_thread: Vec::new(),
        }
    }

    fn partial(&mut self, thread: ThreadId) -> Option<&mut Option<T>> {
        self.partials_per_thread
            .iter_mut()
            .find(|(parse_thread, _)| *parse_thread == thread)
            .map(|(_, partial)| partial)
    }
}

#[derive(Debug)]
pub struct CycleProtectedCache<K, V> {
    /// Read-locked for hits, the common case, so that executions on different threads do not
    /// queue up behind each other.
    entries: RwLock<HashMap<K, Slot<V>>>,
}

impl<K, V> Default for CycleProtectedCache<K, V> {
    fn default() -> Self {
        Self {
            entries: RwLock::new(HashMap::new()),
        }
    }
}

impl<K: Eq + Hash + Clone, V: Clone> CycleProtectedCache<K, V> {
    #[allow(dead_code)]
    pub fn get(&self, key: &K) -> Result<V> {
        let entries = self.entries.read();
        let value = entries
            .get(key)
            .context(ErrorLevel::Detailed, "expected entry not found in cache")?;
        match &value.done {
            None => bail!(
                ErrorLevel::Detailed,
                "unexpected entry in progress in cache"
            ),
            Some(value) => Ok(value.clone()),
        }
    }

    /// Store `value` under `key`, keeping whatever is already there.
    ///
    /// For values that are computed outside the cache and rebuilt identically if the work is
    /// repeated -- the bodies closure desugaring synthesizes. A pass that was interrupted
    /// after registering one leaves an entry behind, and refusing the second registration
    /// would report that collision instead of whatever interrupted the first pass.
    pub fn insert_or_keep(&self, key: K, value: V) {
        let mut entries = self.entries.write();
        match entries.entry(key) {
            hash_map::Entry::Vacant(entry) => {
                entry.insert(Slot::done(value));
            }
            hash_map::Entry::Occupied(mut entry) => {
                entry.get_mut().done.get_or_insert(value);
            }
        }
    }

    /// Return the memoized definition for `key`, parsing it if this is the first request.
    ///
    /// `parse` runs with the cache unlocked, so it is free to resolve other items -- and to
    /// re-enter this cache for a different key.
    pub fn get_or_compute(
        &self,
        key: &K,
        on_cycle: impl FnOnce() -> Error,
        compute: impl FnOnce() -> Result<V>,
    ) -> Result<V> {
        self.get_or_compute_partial(key, on_cycle, |_partial| compute())
    }

    /// Like [`Self::get_or_parse`], but `parse` can publish an incomplete value part-way
    /// through.
    ///
    /// Traits and trait impls need this: resolving a trait's items can lead back to the
    /// trait itself, which is legal Rust, so they publish a skeleton and fill in items as
    /// they are parsed. A re-entrant lookup sees whatever has been published so far --
    /// a snapshot, not a live view, which is the behaviour the hand-rolled version had.
    pub fn get_or_compute_partial(
        &self,
        key: &K,
        on_cycle: impl FnOnce() -> Error,
        compute: impl FnOnce(Partial<'_, K, V>) -> Result<V>,
    ) -> Result<V> {
        if let Some(value) = self
            .entries
            .read()
            .get(key)
            .and_then(|slot| slot.done.as_ref())
        {
            return Ok(value.clone());
        }
        let current_thread = thread::current().id();
        {
            let mut entries = self.entries.write();
            let slot = entries.entry(key.clone()).or_insert_with(|| Slot {
                done: None,
                partials_per_thread: Vec::new(),
            });
            if let Some(value) = &slot.done {
                return Ok(value.clone());
            }
            match slot.partial(current_thread) {
                Some(Some(partial)) => {
                    // An incomplete definition is about to escape into the caller. Anything
                    // derived from it must not be memoized -- see [`Cache`].
                    PARTIAL_EPOCH.set(PARTIAL_EPOCH.get() + 1);
                    return Ok(partial.clone());
                }
                Some(None) => bail!(on_cycle()),
                None => slot.partials_per_thread.push((current_thread, None)),
            }
        }

        let mut result = compute(Partial { cache: self, key });

        let mut entries = self.entries.write();
        if let hash_map::Entry::Occupied(mut entry) = entries.entry(key.clone()) {
            let slot = entry.get_mut();
            slot.partials_per_thread
                .retain(|(thread, _)| *thread != current_thread);
            // If another thread finished first, hand back its value rather than ours. A value
            // can have an identity -- a static *is* its buffer, and its address escapes into
            // running code -- so every caller must get the one copy that the cache keeps
            // alive. Ours would be freed as soon as the caller dropped it.
            result = result.map(|value| slot.done.get_or_insert(value).clone());
            // On failure leave no trace, so the next request retries and can produce a
            // detailed error.
            if slot.done.is_none() && slot.partials_per_thread.is_empty() {
                entry.remove();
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
        on_cycle: impl FnOnce() -> Error,
        compute: impl FnOnce() -> Result<V>,
        f: impl FnOnce(&mut V) -> Result<R>,
    ) -> Result<R> {
        self.modify_partial(key, on_cycle, |_partial| compute(), f)
    }

    /// Drop every entry.
    pub fn clear(&self) {
        self.entries.write().clear();
    }

    pub fn len(&self) -> usize {
        self.entries.read().len()
    }

    /// [`Self::modify`] for a cache whose parse publishes a partial value.
    pub fn modify_partial<R>(
        &self,
        key: &K,
        on_cycle: impl FnOnce() -> Error,
        compute: impl FnOnce(Partial<'_, K, V>) -> Result<V>,
        f: impl FnOnce(&mut V) -> Result<R>,
    ) -> Result<R> {
        self.get_or_compute_partial(key, on_cycle, compute)?;
        let mut entries = self.entries.write();
        match entries.get_mut(key).and_then(|slot| slot.done.as_mut()) {
            Some(value) => f(value),
            // Just resolved above, and the cache is only mutated under this lock.
            None => bail!(ErrorLevel::Detailed, "definition vanished from the cache"),
        }
    }
}

/// Handle for publishing an incomplete definition while it is still being built.
///
/// Handed to the `parse` closure of [`DefinitionCache::get_or_parse_partial`].
pub struct Partial<'a, K, V> {
    cache: &'a CycleProtectedCache<K, V>,
    key: &'a K,
}

impl<K: Eq + Hash + Clone, V> Partial<'_, K, V> {
    /// Make `value` visible to lookups that re-enter this entry before the parse finishes.
    ///
    /// Only the current thread's lookups see it.
    pub fn publish(&self, value: V) {
        let current_thread = thread::current().id();
        let mut entries = self.cache.entries.write();
        if let Some(partial) = entries
            .get_mut(self.key)
            .and_then(|slot| slot.partial(current_thread))
        {
            *partial = Some(value);
        }
    }

    /// Amend the published value -- typically to append an item that has just been parsed.
    pub fn update(
        &self,
        error_level: ErrorLevel,
        f: impl FnOnce(&mut V) -> Result<()>,
    ) -> Result<()> {
        let current_thread = thread::current().id();
        let mut entries = self.cache.entries.write();
        match entries
            .get_mut(self.key)
            .and_then(|slot| slot.partial(current_thread))
        {
            Some(Some(value)) => f(value),
            _ => bail!(error_level, "no partial definition published yet"),
        }
    }
}

thread_local! {
    /// Bumped whenever an incomplete definition escapes into a caller.
    ///
    /// [`Cache::get_or_parse_partial`] hands a re-entrant lookup whatever the parse has
    /// published so far -- a trait impl with only some of its items. That value is transient:
    /// the parse overwrites it with the complete one before returning. Anything *derived* from
    /// it must therefore not be memoized, or the truncated form becomes permanent.
    ///
    /// A `thread_local` suffices: a partial value is only ever handed to the thread that
    /// published it (see [`Slot::partial`]).
    static PARTIAL_EPOCH: Cell<u64> = const { Cell::new(0) };
}

/// Memoized results that are a pure function of their key, failures included.
///
/// Two things differ from [`Cache`]. There is no cycle detection: a re-entrant request for a
/// key still being computed recomputes it rather than reporting a cycle. Substitution has
/// never had cycle detection, so recomputing reproduces today's behaviour exactly, where
/// publishing an `InProgress` marker would turn code that works today into a cycle error.
///
/// And failures *are* stored, which [`Cache`] deliberately does not do. What makes that safe
/// here is that every key carries its [`ErrorLevel`]: the `Detailed` rerun that builds a
/// diagnostic looks under a different key than the `Minimal` probe that failed, so it never
/// inherits a detail-free error. One consequence to be aware of when reading a backtrace: a
/// replayed `Error` carries the backtrace captured at its *first* occurrence.
#[derive(Debug)]
pub struct Cache<K, V> {
    /// Read-locked for hits.
    entries: RwLock<HashMap<TupleKey<K, ErrorLevel>, Result<V>>>,
}

#[derive(Debug, PartialEq, Eq, Hash)]
pub struct TupleKey<T1, T2>(T1, T2);

impl<'a, T1, T2, Q1: ?Sized, Q2: ?Sized> Equivalent<TupleKey<T1, T2>> for (&'a Q1, &'a Q2)
where
    T1: PartialEq,
    T2: PartialEq,
    Q1: Equivalent<T1>,
    Q2: Equivalent<T2>,
{
    fn equivalent(&self, key: &TupleKey<T1, T2>) -> bool {
        self.0.equivalent(&key.0) && self.1.equivalent(&key.1)
    }
}

impl<K, V> Default for Cache<K, V> {
    fn default() -> Self {
        Self {
            entries: RwLock::new(HashMap::new()),
        }
    }
}

impl<K: Eq + Hash + Clone, V: Clone> Cache<K, V> {
    /// The memoized result for `key`, if there is one.
    pub fn get<Q>(&self, key: &Q, error_level: ErrorLevel) -> Option<Result<V>>
    where
        for<'a> (&'a Q, &'a ErrorLevel): Hash + Equivalent<TupleKey<K, ErrorLevel>>,
        Q: ?Sized,
    {
        self.entries.read().get(&(key, &error_level)).cloned()
    }

    /// Return the memoized result for `key`, computing it if this is the first request.
    ///
    /// `compute` runs with the map unlocked, so it is free to re-enter this memo for other
    /// keys.
    pub fn get_or_compute<Q>(
        &self,
        key: &Q,
        error_level: ErrorLevel,
        compute: impl FnOnce() -> Result<V>,
    ) -> Result<V>
    where
        for<'a> (&'a Q, &'a ErrorLevel): Hash + Equivalent<TupleKey<K, ErrorLevel>>,
        Q: ToOwned<Owned = K> + ?Sized,
    {
        if let Some(result) = self.entries.read().get(&(key, &error_level)) {
            return result.clone();
        }

        let epoch = PARTIAL_EPOCH.get();
        let result = compute();

        // An incomplete definition came into view while this ran, so the result may embed it.
        // Hand it back -- it is what the caller would have computed anyway -- but do not let
        // the truncated form outlive the parse that published it.
        if PARTIAL_EPOCH.get() == epoch {
            // A concurrent miss computes the same key twice. Keep and return whichever
            // landed first, so that every caller shares one value -- see
            // [`CycleProtectedCache::get_or_compute_partial`].
            return self
                .entries
                .write()
                .entry(TupleKey(key.to_owned(), error_level))
                .or_insert(result)
                .clone();
        }
        result
    }

    /// Drop every entry.
    pub fn clear(&self) {
        self.entries.write().clear();
    }

    pub fn len(&self) -> usize {
        self.entries.read().len()
    }

    /// Move every entry of `self` into `target`, keeping `target`'s entry for a key both have.
    pub fn move_into(self, target: &Self) {
        let mut target = target.entries.write();
        for (key, value) in self.entries.into_inner() {
            target.entry(key).or_insert(value);
        }
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::error::ErrorId,
        std::sync::{Arc, Barrier},
    };

    /// Run `lookup` on two threads that are both inside `compute` at once, so both miss, and
    /// return what each got back.
    fn race(lookup: impl Fn(&dyn Fn() -> Arc<()>) -> Arc<()> + Sync) -> (Arc<()>, Arc<()>) {
        let barrier = Barrier::new(2);
        let compute = || {
            barrier.wait();
            Arc::new(())
        };
        thread::scope(|scope| {
            let first = scope.spawn(|| lookup(&compute));
            let second = scope.spawn(|| lookup(&compute));
            (first.join().unwrap(), second.join().unwrap())
        })
    }

    #[test]
    fn test_cycle_protected_cache_concurrent_miss_shares_value() {
        let cache = CycleProtectedCache::<u32, Arc<()>>::default();
        let (first, second) = race(|compute| {
            cache
                .get_or_compute(
                    &0,
                    || Error::new_spanless(ErrorId::Internal, "cycle", ErrorLevel::Minimal),
                    || Ok(compute()),
                )
                .unwrap()
        });
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[test]
    fn test_cache_concurrent_miss_shares_value() {
        let cache = Cache::<u32, Arc<()>>::default();
        let (first, second) = race(|compute| {
            cache
                .get_or_compute(&0, ErrorLevel::Minimal, || Ok(compute()))
                .unwrap()
        });
        assert!(Arc::ptr_eq(&first, &second));
    }
}
