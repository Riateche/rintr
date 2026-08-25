#![allow(dead_code)] // TMP

use {
    crate::{Context, ErrorLevel, Result, bail, ensure},
    parking_lot::{ArcMutexGuard, Mutex, RawMutex},
    std::{
        collections::{BTreeMap, btree_map},
        ops::Range,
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

#[derive(Debug)]
pub struct MemoryRef {
    buffer: Weak<Mutex<MemoryBufferInner>>,
    // Range of the buffer's pointer values in host memory.
    buffer_range: Range<usize>,
    // Indices within the buffer corresponding to this ref.
    range: Range<usize>,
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

    pub fn slice(&self, range: Range<usize>) -> Result<MemoryRef> {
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

    pub fn len(&self) -> usize {
        self.range.end - self.range.start
    }

    pub fn load_bool(&self) -> Result<bool> {
        ensure!(
            self.len() == 1,
            ErrorLevel::Detailed,
            "MemoryRef::load_bool: len mismatch"
        );
        let buffer = self.lock_buffer()?;
        match buffer.data[self.range.start] {
            0 => Ok(false),
            1 => Ok(true),
            _ => bail!(
                ErrorLevel::Detailed,
                "MemoryRef::load_bool: invalid byte value"
            ),
        }
    }

    pub fn store_bool(&self, value: bool) -> Result<()> {
        ensure!(
            self.len() == 1,
            ErrorLevel::Detailed,
            "MemoryRef::load_bool: len mismatch"
        );
        let mut buffer = self.lock_buffer()?;
        buffer.data[self.range.start] = value.into();
        Ok(())
    }
}

const EMPTY_BUFFER: LazyLock<MemoryBuffer> = LazyLock::new(|| MemoryBuffer {
    inner: Arc::new(Mutex::new(MemoryBufferInner { data: Vec::new() })),
    range: 0..0,
});

#[derive(Debug)]
struct MemoryInner {
    buffers: BTreeMap<usize, MemoryBuffer>,
}

#[derive(Debug)]
pub struct Memory(Arc<Mutex<MemoryInner>>);

impl Memory {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(MemoryInner {
            buffers: BTreeMap::new(),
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

    pub fn load_ref(&self, range: Range<usize>) -> Result<MemoryRef> {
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
}
