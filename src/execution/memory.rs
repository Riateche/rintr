#![allow(dead_code)] // TMP

use {
    crate::{Context, ErrorLevel, Result, bail, definitions::FunctionDefinition, ensure},
    parking_lot::{ArcMutexGuard, Mutex, RawMutex},
    std::{
        collections::{BTreeMap, btree_map},
        ops::{Range, RangeBounds},
        sync::{Arc, LazyLock, Weak},
    },
};

#[derive(Debug)]
struct MemoryBufferInner {
    data: Vec<u8>,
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

fn ensure_valid_range(self_range: &Range<usize>, new_range: &Range<usize>) -> Result<()> {
    ensure!(
        self_range.contains(&new_range.start)
            && (self_range.contains(&new_range.end) || self_range.end == new_range.end),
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
    pub fn as_ref(&self) -> MemoryRef {
        MemoryRef {
            buffer: Arc::downgrade(&self.inner),
            buffer_range: self.range.clone(),
            range: 0..(self.range.end - self.range.start),
        }
    }

    pub fn create_ref(&self, range: Range<usize>) -> Result<MemoryRef> {
        ensure_valid_range_in_buffer(self.range.end - self.range.start, &range)?;
        Ok(MemoryRef {
            buffer: Arc::downgrade(&self.inner),
            buffer_range: self.range.clone(),
            range,
        })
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
            std::ops::Bound::Unbounded => self.len(),
        };
        let range = start..end;

        ensure_valid_range_in_buffer(self.range.end - self.range.start, &range)?;
        let start = self.range.start + range.start;
        let end = start + (range.end - range.start);
        Ok(MemoryRef {
            buffer: self.buffer.clone(),
            buffer_range: self.buffer_range.clone(),
            range: start..end,
        })
    }

    pub fn empty() -> Self {
        MemoryRef {
            buffer: Arc::downgrade(&EMPTY_BUFFER.inner),
            buffer_range: 0..0,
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
        Ok(())
    }

    pub fn fill(&self, value: u8) -> Result<()> {
        let mut buffer = self.lock_buffer()?;
        buffer.data[self.range.clone()].fill(value);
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
        if Weak::ptr_eq(&self.buffer, &other.buffer) {
            let mut buffer = self.lock_buffer()?;
            buffer
                .data
                .copy_within(other.range.clone(), self.range.start);
        } else {
            let mut self_buffer = self.lock_buffer()?;
            let other_buffer = other.lock_buffer()?;
            self_buffer.data[self.range.clone()]
                .copy_from_slice(&other_buffer.data[other.range.clone()]);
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

    pub fn data_equals(&self, other: &MemoryRef) -> Result<bool> {
        ensure!(
            self.len() == other.len(),
            ErrorLevel::Detailed,
            "MemoryRef::data_equals: len mismatch"
        );
        if self.len() == 0 {
            return Ok(true);
        }
        let output = if Weak::ptr_eq(&self.buffer, &other.buffer) {
            let buffer = self.lock_buffer()?;
            buffer.data[self.range.clone()] == buffer.data[other.range.clone()]
        } else {
            let self_buffer = self.lock_buffer()?;
            let other_buffer = other.lock_buffer()?;
            self_buffer.data[self.range.clone()] == other_buffer.data[other.range.clone()]
        };
        Ok(output)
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
    inner: Arc::new(Mutex::new(MemoryBufferInner { data: Vec::new() })),
    range: 0..0,
});

#[derive(Debug)]
struct MemoryInner {
    buffers: BTreeMap<usize, MemoryBuffer>,
    function_pointers: BTreeMap<usize, FunctionDefinition>,
}

#[derive(Debug)]
pub struct Memory(Arc<Mutex<MemoryInner>>);

impl Memory {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(MemoryInner {
            buffers: BTreeMap::new(),
            function_pointers: BTreeMap::new(),
        })))
    }

    pub fn allocate(&self, size: usize, alignment: usize) -> Result<MemoryRef> {
        let mut inner = self.0.lock();
        if size == 0 {
            return Ok(MemoryRef::empty());
        }
        let allocation_size = size + alignment;
        let data = vec![0; allocation_size];
        let ptr = data.as_ptr().addr();
        let offset = ptr
            .checked_next_multiple_of(alignment)
            .context(crate::ErrorLevel::Detailed, "Memory::allocate ptr overflow")?
            - ptr;

        let buffer = MemoryBuffer {
            range: ptr..ptr + data.len(),
            inner: Arc::new(Mutex::new(MemoryBufferInner { data })),
        };
        match inner.buffers.entry(ptr) {
            btree_map::Entry::Vacant(entry) => {
                entry.insert(buffer.clone());
                buffer.create_ref(offset..offset + size)
            }
            btree_map::Entry::Occupied(_) => {
                bail!(ErrorLevel::Detailed, "Memory::allocate ptr collision");
            }
        }
    }

    pub fn load_ref(&self, addr: usize, size: usize) -> Result<MemoryRef> {
        let range = addr..addr + size;
        let inner = self.0.lock();
        if range.start == range.end {
            return Ok(MemoryRef::empty());
        }
        let (_, buffer) = inner.buffers.range(..=range.start).next_back().context(
            ErrorLevel::Detailed,
            "Memory::load_ref: pointer doesn't correspond to any live buffer",
        )?;
        buffer.create_ref(range.start - buffer.range.start..range.end - buffer.range.start)
    }

    pub fn register_function(&self, function: &FunctionDefinition) {
        let mut inner = self.0.lock();
        if let btree_map::Entry::Vacant(entry) = inner.function_pointers.entry(function.addr()) {
            entry.insert(function.clone());
        }
    }

    pub fn function(&self, addr: usize) -> Result<FunctionDefinition> {
        let inner = self.0.lock();
        Ok(inner
            .function_pointers
            .get(&addr)
            .context(ErrorLevel::Detailed, "invalid function pointer")?
            .clone())
    }
}
