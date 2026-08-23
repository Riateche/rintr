use {
    crate::{Context, ErrorLevel, Result, bail, ensure},
    parking_lot::{ArcMutexGuard, Mutex, RawMutex},
    std::{
        collections::{BTreeMap, btree_map},
        ops::Range,
        ptr::NonNull,
        sync::{Arc, Weak},
    },
};

#[derive(Debug)]
struct MemoryBufferInner {
    data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct MemoryBuffer {
    inner: Arc<Mutex<MemoryBufferInner>>,
    len: usize,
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
    pub fn create_ref(&self, range: Range<usize>) -> Result<MemoryRef> {
        ensure_valid_range(&(0..self.len), &range)?;
        Ok(MemoryRef {
            buffer: Arc::downgrade(&self.inner),
            buffer_len: self.len,
            range,
        })
    }
}

#[derive(Debug)]
struct MemoryRef {
    buffer: Weak<Mutex<MemoryBufferInner>>,
    buffer_len: usize,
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
                len: self.buffer_len,
            })
    }

    pub fn lock_buffer(&self) -> Result<ArcMutexGuard<RawMutex, MemoryBufferInner>> {
        Ok(self.buffer()?.inner.lock_arc())
    }

    pub fn slice(&self, range: Range<usize>) -> Result<MemoryRef> {
        ensure_valid_range(&self.range, &range)?;
        Ok(MemoryRef {
            buffer: self.buffer.clone(),
            buffer_len: self.buffer_len,
            range,
        })
    }
}

#[derive(Debug)]
struct MemoryInner {
    buffers: BTreeMap<usize, MemoryBuffer>,
    empty_buffer: MemoryBuffer,
}

pub struct Memory(Arc<Mutex<MemoryInner>>);

impl Memory {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(MemoryInner {
            buffers: BTreeMap::new(),
            empty_buffer: MemoryBuffer {
                inner: Arc::new(Mutex::new(MemoryBufferInner { data: Vec::new() })),
                len: 0,
            },
        })))
    }

    pub fn allocate(&self, size: usize, alignment: usize) -> Result<MemoryRef> {
        let mut inner = self.0.lock();
        if size == 0 {
            return Ok(MemoryRef {
                buffer: Arc::downgrade(&inner.empty_buffer.inner),
                buffer_len: 0,
                range: alignment..alignment,
            });
        }
        let data = vec![0; size + alignment];
        let ptr = data.as_ptr().addr();
        let start = ptr
            .checked_next_multiple_of(alignment)
            .context(crate::ErrorLevel::Detailed, "Memory::allocate ptr overflow")?;

        let buffer = MemoryBuffer {
            len: data.len(),
            inner: Arc::new(Mutex::new(MemoryBufferInner { data })),
        };
        match inner.buffers.entry(ptr) {
            btree_map::Entry::Vacant(entry) => {
                entry.insert(buffer.clone());
                buffer.create_ref(start..start + size)
            }
            btree_map::Entry::Occupied(_) => {
                bail!(ErrorLevel::Detailed, "Memory::allocate ptr collision");
            }
        }
    }

    pub fn load_ref(&self, ptr: usize, size: usize) -> Result<MemoryRef> {
        let mut inner = self.0.lock();
        if size == 0 {
            return Ok(MemoryRef {
                buffer: Arc::downgrade(&inner.empty_buffer.inner),
                buffer_len: 0,
                range: ptr..ptr,
            });
        }
        let (buffer_start, buffer) = inner.buffers.range(..=ptr).next_back().context(
            ErrorLevel::Detailed,
            "Memory::load_ref: pointer doesn't correspond to any live buffer",
        )?;

        if ptr + size > *buffer_start + buffer.len {
            bail!(
                ErrorLevel::Detailed,
                "Memory::load_ref: pointer doesn't correspond to any live buffer",
            );
        }

        Ok(MemoryRef {
            buffer: Arc::downgrade(&buffer.inner),
            buffer_len: buffer.len,
            range: ptr..ptr + size,
        })
    }
}
