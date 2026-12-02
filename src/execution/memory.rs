#![allow(dead_code)] // TMP

use {
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result, bail, definitions::FunctionDefinition, ensure,
        vtable::Vtable,
    },
    parking_lot::{ArcMutexGuard, Mutex, RawMutex, RwLock},
    std::{
        cmp::Ordering,
        collections::{BTreeMap, btree_map},
        ops::{Deref, DerefMut, Range, RangeBounds},
        sync::{Arc, LazyLock, Weak},
    },
};

/// One bit per byte of a buffer: set means initialized.
#[derive(Debug, PartialEq)]
struct ByteStateTracker {
    /// Byte `i` is bit `i % 64` of `words[i / 64]`.
    words: Vec<u64>,
    len: usize,
}

impl ByteStateTracker {
    fn new(len: usize) -> Self {
        Self {
            words: vec![0; len.div_ceil(64)],
            len,
        }
    }

    /// Call `f` once per word the range touches, with a mask of just the bits inside it.
    fn for_each_word(range: Range<usize>, mut f: impl FnMut(usize, u64)) {
        if range.is_empty() {
            return;
        }
        let (first, last) = (range.start / 64, (range.end - 1) / 64);
        for word in first..=last {
            let low = if word == first { range.start % 64 } else { 0 };
            let high = if word == last {
                (range.end - 1) % 64
            } else {
                63
            };
            let mask = if high - low == 63 {
                u64::MAX
            } else {
                ((1u64 << (high - low + 1)) - 1) << low
            };
            f(word, mask);
        }
    }

    fn ensure_in_bounds(&self, range: &Range<usize>) -> Result<()> {
        ensure!(
            range.end <= self.len,
            ErrorLevel::Detailed,
            "index out of bounds"
        );
        Ok(())
    }

    fn set_initialized(&mut self, range: Range<usize>) -> Result<()> {
        self.ensure_in_bounds(&range)?;
        let words = &mut self.words;
        Self::for_each_word(range, |word, mask| words[word] |= mask);
        Ok(())
    }

    fn set_uninitialized(&mut self, range: Range<usize>) -> Result<()> {
        self.ensure_in_bounds(&range)?;
        let words = &mut self.words;
        Self::for_each_word(range, |word, mask| words[word] &= !mask);
        Ok(())
    }

    /// State-only counterpart of [`Self::set_uninitialized`], for freeing stack space: the
    /// bytes keep whatever they held, since the next frame zeroes itself anyway.
    fn clear_range(&mut self, range: Range<usize>) {
        let words = &mut self.words;
        Self::for_each_word(range, |word, mask| words[word] &= !mask);
    }

    fn is_initialized(&self, range: Range<usize>) -> bool {
        if range.end > self.len {
            return false;
        }
        let words = &self.words;
        let mut all_set = true;
        Self::for_each_word(range, |word, mask| {
            all_set &= words[word] & mask == mask;
        });
        all_set
    }

    /// The state of `range`, for carrying onto another range of the same length.
    ///
    /// `None` means every byte is initialized -- the common case, which
    /// [`Self::apply_state`] can then record in one pass of masks rather than byte by byte.
    fn read_state(&self, range: Range<usize>) -> Result<Option<Vec<bool>>> {
        self.ensure_in_bounds(&range)?;
        if self.is_initialized(range.clone()) {
            return Ok(None);
        }
        Ok(Some(
            range
                .map(|byte| self.is_initialized(byte..byte + 1))
                .collect(),
        ))
    }

    /// Record onto `range` a state read by [`Self::read_state`] from a range of equal length.
    fn apply_state(&mut self, range: Range<usize>, state: Option<Vec<bool>>) -> Result<()> {
        let Some(bytes) = state else {
            return self.set_initialized(range);
        };
        self.ensure_in_bounds(&range)?;
        for (initialized, byte) in bytes.into_iter().zip(range) {
            if initialized {
                self.set_initialized(byte..byte + 1)?;
            } else {
                self.set_uninitialized(byte..byte + 1)?;
            }
        }
        Ok(())
    }

    fn ensure_initialized(&self, range: Range<usize>) -> Result<()> {
        ensure!(
            self.is_initialized(range),
            Error::new_spanless(
                ErrorId::UninitializedMemoryRead,
                "attempt to read uninitialized memory",
                ErrorLevel::Detailed
            )
            .with_secondary_message(Some("uninitialized".into()))
        );
        Ok(())
    }
}

/// A `Vec<u8>` whose exposed bytes begin on a requested alignment.
///
/// Over-allocates and offsets into itself rather than going through `alloc::alloc`:
/// interpreted pointers are real host addresses, so an alignment has to be real too, and
/// this buys one with no `unsafe` and no manual `Drop`.
#[derive(Debug)]
struct AlignedBuffer {
    data: Vec<u8>,
    /// Where the exposed bytes start within `data`.
    offset: usize,
    /// How many bytes are exposed, which is what was asked for rather than what was
    /// allocated.
    len: usize,
}

impl AlignedBuffer {
    fn new(len: usize, alignment: usize) -> Result<Self> {
        ensure!(
            alignment.is_power_of_two(),
            ErrorLevel::Detailed,
            "memory: alignment {alignment} is not a power of two"
        );
        // `max(1)` so that every buffer gets an address of its own: a zero-length `Vec`
        // allocates nothing and reports the same dangling sentinel for all of them, which
        // `Memory::allocate_buffer` would take for a pointer collision.
        let size = len
            .max(1)
            .checked_add(alignment - 1)
            .context(ErrorLevel::Detailed, "memory: allocation size overflow")?;
        let data = vec![0; size];
        let base = data.as_ptr().addr();
        let offset = base
            .checked_next_multiple_of(alignment)
            .context(ErrorLevel::Detailed, "memory: allocation address overflow")?
            - base;
        Ok(Self { data, offset, len })
    }

    fn empty() -> Self {
        Self {
            data: Vec::new(),
            offset: 0,
            len: 0,
        }
    }
}

impl Deref for AlignedBuffer {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.data[self.offset..self.offset + self.len]
    }
}

impl DerefMut for AlignedBuffer {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.data[self.offset..self.offset + self.len]
    }
}

#[derive(Debug)]
struct MemoryBufferInner {
    data: AlignedBuffer,
    state: ByteStateTracker,
}

#[derive(Debug, Clone)]
pub struct MemoryBuffer {
    inner: Arc<Mutex<MemoryBufferInner>>,
    // Range of pointer values in host memory.
    range: Range<usize>,
}

fn ensure_valid_range_in_buffer(buffer_len: usize, new_range: &Range<usize>) -> Result<()> {
    ensure!(
        new_range.end <= buffer_len,
        ErrorLevel::Detailed,
        "memory: range out of bounds"
    );
    ensure!(
        new_range.start <= new_range.end,
        ErrorLevel::Detailed,
        "memory: backwards range"
    );
    Ok(())
}

impl MemoryBuffer {
    fn new(buf: AlignedBuffer) -> Self {
        let start = buf.as_ptr().addr();
        MemoryBuffer {
            range: start..start + buf.len(),
            inner: Arc::new(Mutex::new(MemoryBufferInner {
                state: ByteStateTracker::new(buf.len()),
                data: buf,
            })),
        }
    }

    pub fn as_ref(&self) -> MemoryRef {
        MemoryRef {
            buffer: Arc::downgrade(&self.inner),
            buffer_range: self.range.clone(),
            range: 0..(self.range.end - self.range.start),
        }
    }

    /// Uninitialize `range`, which a popped frame uses to retire its own bytes.
    ///
    /// Deliberately not "uninitialize everything above the stack pointer": that is the same
    /// thing, because every byte above it was already retired by whichever frame last used
    /// it, but it costs a pass over the whole buffer's state rather than over one frame's.
    pub fn set_uninitialized_range(&self, range: Range<usize>) -> Result<()> {
        let mut inner = self.inner.lock();
        ensure!(
            range.end <= inner.state.len,
            ErrorLevel::Detailed,
            "memory: range out of bounds"
        );
        inner.state.clear_range(range);
        Ok(())
    }

    pub fn create_ref(&self, range: Range<usize>) -> Result<MemoryRef> {
        ensure_valid_range_in_buffer(self.range.end - self.range.start, &range)?;
        Ok(MemoryRef {
            buffer: Arc::downgrade(&self.inner),
            buffer_range: self.range.clone(),
            range,
        })
    }

    pub fn range(&self) -> &Range<usize> {
        &self.range
    }
}

#[derive(Debug, Clone)]
pub struct MemoryRef {
    buffer: Weak<Mutex<MemoryBufferInner>>,
    // Range of the buffer's pointer values in host memory.
    buffer_range: Range<usize>,
    // Indices within the buffer corresponding to this ref.
    range: Range<usize>,
}

pub trait MemoryLoad: Sized {
    fn load_from_memory(source: &MemoryRef) -> Result<Self>;
}

pub trait MemoryStore {
    fn store_to_memory(&self, destination: &MemoryRef) -> Result<()>;
}

macro_rules! load_store_int {
    ($ty:ty, $load:ident, $store:ident) => {
        impl MemoryLoad for $ty {
            fn load_from_memory(source: &MemoryRef) -> Result<Self> {
                let buffer = source.lock_buffer()?;
                buffer.state.ensure_initialized(source.range.clone())?;
                Ok(<$ty>::from_ne_bytes(
                    buffer.data[source.range.clone()]
                        .try_into()
                        .context(ErrorLevel::Detailed, "MemoryRef::load_int: len mismatch")?,
                ))
            }
        }
        impl MemoryStore for $ty {
            fn store_to_memory(&self, destination: &MemoryRef) -> Result<()> {
                let bytes = self.to_ne_bytes();
                ensure!(
                    destination.len() == bytes.len(),
                    ErrorLevel::Detailed,
                    "MemoryRef::store_int: len mismatch"
                );
                let mut buffer = destination.lock_buffer()?;
                buffer.data[destination.range.clone()].copy_from_slice(&bytes);
                buffer.state.set_initialized(destination.range.clone())?;
                Ok(())
            }
        }
    };
}

load_store_int!(i8, load_i8, store_i8);
load_store_int!(i16, load_i16, store_i16);
load_store_int!(i32, load_i32, store_i32);
load_store_int!(i64, load_i64, store_i64);
load_store_int!(i128, load_i128, store_i128);
load_store_int!(u8, load_u8, store_u8);
load_store_int!(u16, load_u16, store_u16);
load_store_int!(u32, load_u32, store_u32);
load_store_int!(u64, load_u64, store_u64);
load_store_int!(u128, load_u128, store_u128);
load_store_int!(isize, load_isize, store_isize);
load_store_int!(usize, load_usize, store_usize);
load_store_int!(f32, load_usize, store_usize);
load_store_int!(f64, load_usize, store_usize);

impl MemoryLoad for bool {
    fn load_from_memory(source: &MemoryRef) -> Result<Self> {
        ensure!(
            source.len() == 1,
            ErrorLevel::Detailed,
            "MemoryRef::load_bool: len mismatch"
        );
        let buffer = source.lock_buffer()?;
        buffer.state.ensure_initialized(source.range.clone())?;
        match buffer.data[source.range.start] {
            0 => Ok(false),
            1 => Ok(true),
            _ => bail!(
                ErrorLevel::Detailed,
                "MemoryRef::load_bool: invalid byte value"
            ),
        }
    }
}

impl MemoryStore for bool {
    fn store_to_memory(&self, destination: &MemoryRef) -> Result<()> {
        ensure!(
            destination.len() == 1,
            ErrorLevel::Detailed,
            "MemoryRef::load_bool: len mismatch"
        );
        let mut buffer = destination.lock_buffer()?;
        buffer.data[destination.range.start] = (*self).into();
        buffer.state.set_initialized(destination.range.clone())?;
        Ok(())
    }
}

impl MemoryLoad for char {
    fn load_from_memory(source: &MemoryRef) -> Result<Self> {
        let value = u32::load_from_memory(source)?;
        value
            .try_into()
            .context(ErrorLevel::Detailed, "invalid char value")
    }
}

impl MemoryStore for char {
    fn store_to_memory(&self, destination: &MemoryRef) -> Result<()> {
        u32::from(*self).store_to_memory(destination)
    }
}

fn bounds_to_range(range: impl RangeBounds<usize>, len: usize) -> Result<Range<usize>> {
    let start = match range.start_bound() {
        std::ops::Bound::Included(v) => *v,
        std::ops::Bound::Excluded(v) => v
            .checked_add(1)
            .context(ErrorLevel::Detailed, "range bound overflow")?,
        std::ops::Bound::Unbounded => 0,
    };
    let end = match range.end_bound() {
        std::ops::Bound::Included(v) => v
            .checked_add(1)
            .context(ErrorLevel::Detailed, "range bound overflow")?,
        std::ops::Bound::Excluded(v) => *v,
        std::ops::Bound::Unbounded => len,
    };
    Ok(start..end)
}

impl MemoryRef {
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    pub fn buffer(&self) -> Result<MemoryBuffer> {
        self.buffer
            .upgrade()
            .context(crate::ErrorLevel::Detailed, "dangling reference access")
            .map(|inner| MemoryBuffer {
                inner,
                range: self.buffer_range.clone(),
            })
    }

    fn lock_buffer(&self) -> Result<ArcMutexGuard<RawMutex, MemoryBufferInner>> {
        Ok(self.buffer()?.inner.lock_arc())
    }

    pub fn slice(&self, range: impl RangeBounds<usize>) -> Result<MemoryRef> {
        let range = bounds_to_range(range, self.len())?;

        ensure_valid_range_in_buffer(self.range.end - self.range.start, &range)?;
        let start = self.range.start + range.start;
        let end = start + (range.end - range.start);
        Ok(MemoryRef {
            buffer: self.buffer.clone(),
            buffer_range: self.buffer_range.clone(),
            range: start..end,
        })
    }

    /// Memory of a `()` that lives nowhere in particular: the output of a call returning
    /// `()` that has no place to write it to.
    ///
    /// Only for a value whose type is exactly `()`. The address is the dangling one for
    /// that type -- its alignment, which is 1 -- so it is non-null like any other place.
    pub fn unit() -> Self {
        Self::zero_sized(align_of::<()>())
    }

    /// No bytes, at `addr`, for an address inside no live buffer.
    ///
    /// A zero-sized access is valid wherever the pointer points, so a dangling one -- what an
    /// empty `Vec` holds -- still has to resolve to memory that reports the same address.
    pub fn zero_sized(addr: usize) -> Self {
        MemoryRef {
            buffer: Arc::downgrade(&EMPTY_BUFFER.inner),
            buffer_range: addr..addr,
            range: 0..0,
        }
    }

    pub fn set_from_slice(&self, other: &[u8]) -> Result<()> {
        ensure!(
            self.len() == other.len(),
            ErrorLevel::Detailed,
            "MemoryRef::set_from_slice: len mismatch"
        );
        let mut buffer = self.lock_buffer()?;
        buffer.data[self.range.clone()].copy_from_slice(other);
        buffer.state.set_initialized(self.range.clone())?;
        Ok(())
    }

    pub fn load_bytes(&self) -> Result<Vec<u8>> {
        let buffer = self.lock_buffer()?;
        buffer.state.ensure_initialized(self.range.clone())?;
        Ok(buffer.data[self.range.clone()].to_vec())
    }

    pub fn fill(&self, value: u8) -> Result<()> {
        let mut buffer = self.lock_buffer()?;
        buffer.data[self.range.clone()].fill(value);
        buffer.state.set_initialized(self.range.clone())?;
        Ok(())
    }

    /// Overwrite bytes without recording that they are initialized.
    ///
    /// For the frame's init-flag region only. It is filled once when the frame is set up,
    /// which is what records it, and stays initialized for the frame's life -- so every later
    /// flag write was re-recording a fact nothing had unrecorded. Callers outside that region
    /// must use [`Self::fill`].
    pub fn fill_untracked(&self, value: u8) -> Result<()> {
        let mut buffer = self.lock_buffer()?;
        buffer.data[self.range.clone()].fill(value);
        Ok(())
    }

    /// [`Self::are_all_bytes_equal_to`] without the initialization check. Same caveat as
    /// [`Self::fill_untracked`].
    pub fn all_bytes_equal_to_untracked(&self, value: u8) -> Result<bool> {
        let buffer = self.lock_buffer()?;
        Ok(buffer.data[self.range.clone()]
            .iter()
            .all(|byte| *byte == value))
    }

    pub fn unset(&self) -> Result<()> {
        let mut buffer = self.lock_buffer()?;
        buffer.data[self.range.clone()].fill(0);
        buffer.state.set_uninitialized(self.range.clone())?;
        Ok(())
    }

    pub fn set_from(&self, other: &MemoryRef) -> Result<()> {
        ensure!(
            self.len() == other.len(),
            ErrorLevel::Detailed,
            "MemoryRef::set_from: len mismatch"
        );
        if self.len() == 0 {
            return Ok(());
        }
        // A copy does not read the bytes it moves, so an uninitialized one arrives
        // uninitialized rather than failing here: whether a byte holds a value belongs to
        // the byte. That is what carries the padding of a smaller enum variant, and of a
        // union field narrower than its union, along with the value. Reading a value out of
        // those bytes is what fails, in `load_value` and the comparisons below.
        if Weak::ptr_eq(&self.buffer, &other.buffer) {
            let mut buffer = self.lock_buffer()?;
            let state = buffer.state.read_state(other.range.clone())?;
            buffer
                .data
                .copy_within(other.range.clone(), self.range.start);
            buffer.state.apply_state(self.range.clone(), state)?;
        } else {
            let mut self_buffer = self.lock_buffer()?;
            let other_buffer = other.lock_buffer()?;
            let state = other_buffer.state.read_state(other.range.clone())?;
            self_buffer.data[self.range.clone()]
                .copy_from_slice(&other_buffer.data[other.range.clone()]);
            self_buffer.state.apply_state(self.range.clone(), state)?;
        }
        Ok(())
    }

    pub fn set_from_multiple(&self, other: &[MemoryRef]) -> Result<()> {
        ensure!(
            self.len() == other.iter().map(|m| m.len()).sum(),
            ErrorLevel::Detailed,
            "MemoryRef::set_from_multiple: len mismatch"
        );
        let mut pos = 0;
        for item in other {
            self.slice(pos..pos + item.len())?.set_from(item)?;
            pos += item.len();
        }
        Ok(())
    }

    /// Whether every byte of this reference holds `value`.
    pub fn are_all_bytes_equal_to(&self, value: u8) -> Result<bool> {
        let buffer = self.lock_buffer()?;
        buffer.state.ensure_initialized(self.range.clone())?;
        Ok(buffer.data[self.range.clone()]
            .iter()
            .all(|byte| *byte == value))
    }

    pub fn data_equals(&self, other: &MemoryRef) -> Result<bool> {
        self.with_both_data(other, "data_equals", |a, b| a == b)
    }

    /// Order the bytes of two refs of the same length, lexicographically (`memcmp`).
    pub fn compare_data(&self, other: &MemoryRef) -> Result<Ordering> {
        self.with_both_data(other, "compare_data", |a, b| a.cmp(b))
    }

    /// Hand both refs' bytes to `f`, locking each buffer exactly once.
    ///
    /// The two refs may name the same buffer, which must then not be locked twice. Every
    /// byte read has to be initialized: an uninitialized one has no value to compare, which
    /// is what makes `raw_eq` reject a value carrying padding.
    fn with_both_data<T>(
        &self,
        other: &MemoryRef,
        name: &str,
        f: impl FnOnce(&[u8], &[u8]) -> T,
    ) -> Result<T> {
        ensure!(
            self.len() == other.len(),
            ErrorLevel::Detailed,
            "MemoryRef::{name}: len mismatch"
        );
        if self.len() == 0 {
            return Ok(f(&[], &[]));
        }
        if Weak::ptr_eq(&self.buffer, &other.buffer) {
            let buffer = self.lock_buffer()?;
            buffer.state.ensure_initialized(self.range.clone())?;
            buffer.state.ensure_initialized(other.range.clone())?;
            Ok(f(
                &buffer.data[self.range.clone()],
                &buffer.data[other.range.clone()],
            ))
        } else {
            let self_buffer = self.lock_buffer()?;
            self_buffer.state.ensure_initialized(self.range.clone())?;
            let other_buffer = other.lock_buffer()?;
            other_buffer.state.ensure_initialized(other.range.clone())?;
            Ok(f(
                &self_buffer.data[self.range.clone()],
                &other_buffer.data[other.range.clone()],
            ))
        }
    }

    /// Whether every byte here holds a value.
    /// Unlike the load operation, hitting uninitialized bytes here is `Ok(false)`, not an error.
    pub fn is_initialized(&self) -> Result<bool> {
        if self.len() == 0 {
            return Ok(true);
        }
        Ok(self.lock_buffer()?.state.is_initialized(self.range.clone()))
    }

    pub fn data_equals_slice(&self, other: &[u8]) -> Result<bool> {
        ensure!(
            self.len() == other.len(),
            ErrorLevel::Detailed,
            "MemoryRef::data_equals: len mismatch"
        );
        if self.len() == 0 {
            return Ok(true);
        }
        let buffer = self.lock_buffer()?;
        buffer.state.ensure_initialized(self.range.clone())?;
        Ok(&buffer.data[self.range.clone()] == other)
    }

    pub fn len(&self) -> usize {
        self.range.end - self.range.start
    }

    pub fn load_fn(&self, memory: &Memory) -> Result<FunctionDefinition> {
        memory.function(self.load_value()?)
    }

    pub fn store_fn(&self, function: &FunctionDefinition, memory: &Memory) -> Result<()> {
        memory.register_function(function);
        ensure!(
            self.len() == size_of::<usize>(),
            ErrorLevel::Detailed,
            "MemoryRef::store_fn: len mismatch"
        );
        self.store_value(&function.addr())
    }

    pub fn load_value<T: MemoryLoad>(&self) -> Result<T> {
        T::load_from_memory(self)
    }
    pub fn store_value<T: MemoryStore>(&self, value: &T) -> Result<()> {
        value.store_to_memory(self)
    }
    pub fn store_and_clone<T: MemoryStore>(&self, value: &T) -> Result<Self> {
        value.store_to_memory(self)?;
        Ok(self.clone())
    }

    pub fn addr(&self) -> usize {
        self.buffer_range.start + self.range.start
    }
}

static EMPTY_BUFFER: LazyLock<MemoryBuffer> = LazyLock::new(|| MemoryBuffer {
    inner: Arc::new(Mutex::new(MemoryBufferInner {
        data: AlignedBuffer::empty(),
        state: ByteStateTracker::new(0),
    })),
    range: 0..0,
});

#[derive(Debug)]
struct MemoryInner {
    buffers: BTreeMap<usize, MemoryBuffer>,
    function_pointers: BTreeMap<usize, FunctionDefinition>,
    /// Vtables by address, so that following a trait object pointer can recover the type
    /// that was erased. Append-only, like `function_pointers`: an address handed to
    /// interpreted code has to stay meaningful.
    vtables: BTreeMap<usize, Arc<Vtable>>,
}

/// All interpreted memory of one interpreter, shared by every execution on it.
///
/// Read-locked for lookups, which is most uses: executions on different threads run
/// side by side and only contend when allocating or freeing.
#[derive(Debug, Clone)]
pub struct Memory(Arc<RwLock<MemoryInner>>);

impl Memory {
    pub fn new() -> Self {
        Self(Arc::new(RwLock::new(MemoryInner {
            buffers: BTreeMap::new(),
            function_pointers: BTreeMap::new(),
            vtables: BTreeMap::new(),
        })))
    }

    pub fn allocate_buffer(&self, size: usize, alignment: usize) -> Result<OwnedMemoryBuffer> {
        let data = AlignedBuffer::new(size, alignment)?;
        let ptr = data.as_ptr().addr();
        let buffer = MemoryBuffer::new(data);
        let mut inner = self.0.write();
        match inner.buffers.entry(ptr) {
            btree_map::Entry::Vacant(entry) => {
                entry.insert(buffer.clone());
                Ok(OwnedMemoryBuffer {
                    memory: self.clone(),
                    buffer,
                    deallocate: true,
                })
            }
            btree_map::Entry::Occupied(_) => {
                bail!(ErrorLevel::Detailed, "Memory::allocate ptr collision");
            }
        }
    }

    /// Delete a buffer, freeing associated host memory.
    /// Every [`MemoryRef`] into it dangles afterwards.
    pub fn deallocate_buffer(&self, buffer: &MemoryBuffer) {
        self.0.write().buffers.remove(&buffer.range.start);
    }

    pub fn deallocate_buffer_by_addr(&self, addr: usize) -> Result<()> {
        let mut inner = self.0.write();
        let (range_start, _) = inner.buffers.range(..=addr).next_back().context(
            ErrorLevel::Detailed,
            "Memory::deallocate_buffer_by_addr: pointer doesn't correspond to any live buffer",
        )?;
        let range_start = *range_start;
        inner.buffers.remove(&range_start);
        Ok(())
    }

    /// The `size` bytes at `addr`, in the live buffer that holds them.
    ///
    /// No bytes are still somewhere: a zero-sized ref keeps both its address and the buffer
    /// the address is in, one past the end included. Only when no live buffer holds the
    /// address does it fall back to [`MemoryRef::zero_sized`], since a zero-sized access is
    /// valid at a dangling address too.
    pub fn load_ref(&self, addr: usize, size: usize) -> Result<MemoryRef> {
        let inner = self.0.read();
        let found = inner
            .buffers
            .range(..=addr)
            .next_back()
            .context(
                ErrorLevel::Detailed,
                "Memory::load_ref: pointer doesn't correspond to any live buffer",
            )
            .and_then(|(_, buffer)| {
                let start = addr - buffer.range.start;
                let end = start
                    .checked_add(size)
                    .context(ErrorLevel::Detailed, "memory: range out of bounds")?;
                buffer.create_ref(start..end)
            });
        if size == 0 && found.is_err() {
            return Ok(MemoryRef::zero_sized(addr));
        }
        found
    }

    pub fn register_function(&self, function: &FunctionDefinition) {
        if self
            .0
            .read()
            .function_pointers
            .contains_key(&function.addr())
        {
            return;
        }
        let mut inner = self.0.write();
        if let btree_map::Entry::Vacant(entry) = inner.function_pointers.entry(function.addr()) {
            entry.insert(function.clone());
        }
    }

    pub fn register_vtable(&self, vtable: &Arc<Vtable>) {
        if self.0.read().vtables.contains_key(&vtable.addr()) {
            return;
        }
        let mut inner = self.0.write();
        if let btree_map::Entry::Vacant(entry) = inner.vtables.entry(vtable.addr()) {
            entry.insert(vtable.clone());
        }
    }

    pub fn vtable(&self, addr: usize) -> Result<Arc<Vtable>> {
        let inner = self.0.read();
        Ok(inner
            .vtables
            .get(&addr)
            .context(ErrorLevel::Detailed, "invalid vtable pointer")?
            .clone())
    }

    pub fn function(&self, addr: usize) -> Result<FunctionDefinition> {
        let inner = self.0.read();
        Ok(inner
            .function_pointers
            .get(&addr)
            .context(ErrorLevel::Detailed, "invalid function pointer")?
            .clone())
    }
}

#[derive(Debug)]
pub struct OwnedMemoryBuffer {
    memory: Memory,
    buffer: MemoryBuffer,
    deallocate: bool,
}

impl OwnedMemoryBuffer {
    pub fn buffer(&self) -> &MemoryBuffer {
        &self.buffer
    }

    pub fn as_ref(&self) -> MemoryRef {
        self.buffer.as_ref()
    }

    pub fn keep(&mut self) {
        self.deallocate = false;
    }
}

impl Drop for OwnedMemoryBuffer {
    fn drop(&mut self) {
        if self.deallocate {
            self.memory.deallocate_buffer(&self.buffer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_aligned_buffer_starts_on_its_alignment() {
        for alignment in [1, 2, 4, 8, 16, 4096] {
            for len in [0, 1, 7, 64, 1000] {
                let buffer = AlignedBuffer::new(len, alignment).unwrap();
                assert_eq!(buffer.len(), len);
                assert_eq!(buffer.as_ptr().addr() % alignment, 0);
                assert!(buffer.iter().all(|byte| *byte == 0));
            }
        }
    }

    #[test]
    fn an_alignment_must_be_a_power_of_two() {
        assert!(AlignedBuffer::new(8, 0).is_err());
        assert!(AlignedBuffer::new(8, 3).is_err());
        assert!(AlignedBuffer::new(8, 24).is_err());
    }

    /// Two zero-length buffers must not share an address: `Memory::allocate_buffer` keys its
    /// map by one, and a `Vec` that allocates nothing reports the same dangling sentinel
    /// for every instance.
    #[test]
    fn zero_length_buffers_have_addresses_of_their_own() {
        let first = AlignedBuffer::new(0, 1).unwrap();
        let second = AlignedBuffer::new(0, 1).unwrap();
        assert_ne!(first.as_ptr().addr(), second.as_ptr().addr());
    }

    /// No bytes inside a buffer are still inside it: the ref keeps the address and the
    /// buffer, at every offset up to one past the end.
    #[test]
    fn a_zero_sized_ref_keeps_its_address_and_buffer() {
        let memory = Memory::new();
        let buffer = memory.allocate_buffer(16, 8).unwrap();
        let range = buffer.buffer().range().clone();
        for addr in [range.start, range.start + 5, range.end] {
            let loaded = memory.load_ref(addr, 0).unwrap();
            assert_eq!(loaded.addr(), addr);
            assert_eq!(loaded.len(), 0);
            assert_eq!(loaded.buffer().unwrap().range(), &range);
            assert!(Weak::ptr_eq(&loaded.buffer, &buffer.as_ref().buffer));
        }
    }

    /// A dangling address is in no buffer, and a zero-sized ref to it still reports it.
    #[test]
    fn a_zero_sized_ref_to_a_dangling_address_keeps_the_address() {
        let memory = Memory::new();
        let loaded = memory.load_ref(8, 0).unwrap();
        assert_eq!(loaded.addr(), 8);
        assert_eq!(loaded.len(), 0);
        assert!(loaded.is_initialized().unwrap());

        // Freed memory is dangling as well.
        let buffer = memory.allocate_buffer(16, 8).unwrap();
        let addr = buffer.buffer().range().start;
        drop(buffer);
        assert_eq!(memory.load_ref(addr, 0).unwrap().addr(), addr);
    }

    #[test]
    fn a_sized_ref_needs_a_live_buffer() {
        let memory = Memory::new();
        assert!(memory.load_ref(8, 1).is_err());
        let buffer = memory.allocate_buffer(16, 8).unwrap();
        let range = buffer.buffer().range().clone();
        assert!(memory.load_ref(range.start, 16).is_ok());
        assert!(memory.load_ref(range.start + 8, 16).is_err());
        assert!(memory.load_ref(range.end, 1).is_err());
    }
}
