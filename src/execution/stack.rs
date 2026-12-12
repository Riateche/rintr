//! The interpreted call stack.
//!
//! One buffer per interpreted thread, bump-allocated per call. A frame is
//! released when the call that pushed it returns.
//!
//! The region is allocated through [`Memory`]. That is
//! what keeps interpreted pointers working: a `&T` into a local is stored as the real host
//! address of a byte in this buffer, and [`Memory::load_ref`] resolves such an address by
//! looking up the buffer that contains it.

use {
    crate::{
        Error, ErrorId, ErrorLevel, Result, ensure,
        error::Context,
        execution::{Memory, MemoryRef, memory::OwnedMemoryBuffer},
    },
    std::cmp::max,
};

/// Bytes reserved for the interpreted call stack.
pub const DEFAULT_STACK_SIZE: usize = 8 * 1024 * 1024;

/// Native stack for the thread interpreted code runs on.
///
/// Executing a call recurses in Rust (`Rvalue::execute` -> `call_function` ->
/// `Body::execute_inner` -> `Block::execute` -> ...), and that costs far more host stack than
/// the interpreted frame itself: measured at ~51 KB per interpreted call in a debug
/// build and ~5.5 KB in release. On the default 8 MB thread stack that would cap interpreted
/// recursion at ~160 frames in a debug build, so execution gets a thread of its own. This is
/// virtual address space; pages are committed only as they are touched.
#[cfg(not(target_family = "wasm"))]
const EXECUTION_STACK_SIZE: usize = 256 * 1024 * 1024;

/// How deep interpreted calls may nest.
///
/// It provides some protection against native stack overflow in the interpreter.
#[cfg(not(target_family = "wasm"))]
pub const DEFAULT_MAX_CALL_DEPTH: usize = 2000;

/// How deep interpreted calls may nest.
///
/// On wasm, interpreted calls recurse on the engine's own call stack, which is small (about
/// 1 MB in browsers) and cannot be configured by a web page. An interpreted call was measured
/// at ~1.5 KB of it in V8, and overflowing it is a trap rather than an error. This also bounds
/// const evaluation while packages are loaded, which always runs with the default limit.
#[cfg(target_family = "wasm")]
pub const DEFAULT_MAX_CALL_DEPTH: usize = 200;

/// Run `f` on a thread with a stack big enough to interpret deeply nested calls.
///
/// A panic in `f` -- how arithmetic overflow and division by zero are reported today -- is
/// resumed on the calling thread, so callers see it as if `f` had run inline.
#[cfg(not(target_family = "wasm"))]
pub fn with_execution_stack<T: Send>(f: impl FnOnce() -> T + Send) -> Result<T> {
    use std::{panic::resume_unwind, thread};

    thread::scope(|scope| {
        let handle = thread::Builder::new()
            .stack_size(EXECUTION_STACK_SIZE)
            .spawn_scoped(scope, f)
            .context(ErrorLevel::Detailed, "failed to spawn the execution thread")?;
        match handle.join() {
            Ok(value) => Ok(value),
            Err(panic) => resume_unwind(panic),
        }
    })
}

/// Run `f` inline: wasm has no threads to move it to. The stack it gets is whatever the module
/// was linked with and the engine allows.
#[cfg(target_family = "wasm")]
pub fn with_execution_stack<T: Send>(f: impl FnOnce() -> T + Send) -> Result<T> {
    Ok(f())
}

/// What the stack buffer itself is aligned to, and the floor for a frame.
///
/// Every primitive needs this much or less, so a frame only ever has to be aligned further
/// than this when a `#[repr(align(N))]` local asks for it.
const FRAME_ALIGNMENT: usize = 16;

/// How much room a program gets to run in.
///
/// Configuration, not state: a [`Stack`] is built from this every time execution starts.
#[derive(Debug, Clone, Copy)]
pub struct StackConfig {
    pub size: usize,
    pub max_call_depth: usize,
}

impl Default for StackConfig {
    fn default() -> Self {
        Self {
            size: DEFAULT_STACK_SIZE,
            max_call_depth: DEFAULT_MAX_CALL_DEPTH,
        }
    }
}

/// The interpreted call stack.
///
/// Belongs to the execution it was set up for, not to the interpreter, and is reached through
/// [`ExecutionContext`](crate::execution::ExecutionContext) while that execution runs.
#[derive(Debug)]
pub struct Stack {
    memory: OwnedMemoryBuffer,
    /// Offset in the buffer of the first byte no live frame uses.
    free_stack_space_start_pos: usize,
    /// Bytes still available for new frames.
    free_stack_space_len: usize,
    /// Live frames.
    call_depth: usize,
    max_call_depth: usize,
}

impl Stack {
    /// Reserve the room a program runs in.
    pub fn new(owner: &Memory, config: StackConfig) -> Result<Self> {
        ensure!(
            config.size > 0,
            ErrorLevel::Detailed,
            "stack size must not be zero"
        );
        Ok(Self {
            memory: owner.allocate_buffer(config.size, FRAME_ALIGNMENT)?,
            free_stack_space_start_pos: 0,
            free_stack_space_len: config.size,
            call_depth: 0,
            max_call_depth: config.max_call_depth,
        })
    }

    /// Reserve `size` bytes for a call frame, aligned to `alignment`.
    ///
    /// The frame's bytes are zeroed and marked uninitialized, so a call cannot observe what
    /// the call that previously occupied those bytes left behind. Hand the frame back to
    /// [`pop_frame`](Self::pop_frame) when the call returns.
    pub fn push_frame(
        &mut self,
        size: usize,
        alignment: usize,
        error_level: ErrorLevel,
    ) -> Result<StackFrame> {
        // Aligned by host address rather than by offset in the buffer: that address is what
        // an interpreted pointer into a local is made of, and it lets a frame be aligned more
        // strictly than the buffer itself -- which `#[repr(align(N))]` can ask for.
        let base = self.memory.buffer().range().start;
        let start = (base + self.free_stack_space_start_pos)
            .checked_next_multiple_of(max(alignment, FRAME_ALIGNMENT))
            .context(ErrorLevel::Detailed, "stack frame address overflow")?
            - base;
        let needed = (start - self.free_stack_space_start_pos) + size;
        ensure!(
            needed <= self.free_stack_space_len && self.call_depth < self.max_call_depth,
            self.overflow_error(error_level)
        );

        let memory = self.memory.buffer().create_ref(start..start + size)?;
        memory.unset()?;

        let frame = StackFrame {
            memory,
            previous_free_stack_space_start_pos: self.free_stack_space_start_pos,
            previous_free_stack_space_len: self.free_stack_space_len,
        };
        self.free_stack_space_start_pos = start + size;
        self.free_stack_space_len -= needed;
        self.call_depth += 1;
        Ok(frame)
    }

    /// Stack memory for a frame with no locals: no bytes, at the top of the stack.
    ///
    /// For the frame an execution starts from, which only exists so that the first real
    /// call has a caller.
    pub fn empty_frame_memory(&self) -> Result<MemoryRef> {
        let top = self.free_stack_space_start_pos;
        self.memory.buffer().create_ref(top..top)
    }

    /// Release a frame, and with it anything still pushed on top of it.
    pub fn pop_frame(&mut self, frame: StackFrame) -> Result<()> {
        let retired = frame.previous_free_stack_space_start_pos..self.free_stack_space_start_pos;
        self.free_stack_space_start_pos = frame.previous_free_stack_space_start_pos;
        self.free_stack_space_len = frame.previous_free_stack_space_len;
        self.call_depth -= 1;
        // Nothing from here up is live any more, so what was written there stops counting as
        // initialized. Only this frame's own span needs retiring -- everything above it was
        // already retired by whichever frame last reached that far.
        self.memory.buffer().set_uninitialized_range(retired)
    }

    /// Both limits report the same thing to the program being run: it recursed too deep.
    fn overflow_error(&self, error_level: ErrorLevel) -> Error {
        let message = if self.call_depth >= self.max_call_depth {
            format!(
                "stack overflow: maximum call depth ({}) reached",
                self.max_call_depth
            )
        } else {
            "stack overflow".to_owned()
        };
        Error::new_spanless_with_secondary(
            ErrorId::StackOverflow,
            message,
            "stack overflow",
            error_level,
        )
    }
}

/// A live call frame, handed back to [`Stack::pop_frame`] when the call returns.
#[derive(Debug)]
#[must_use]
pub struct StackFrame {
    memory: MemoryRef,
    // Values before adding this frame.
    previous_free_stack_space_start_pos: usize,
    previous_free_stack_space_len: usize,
}

impl StackFrame {
    pub fn memory(&self) -> &MemoryRef {
        &self.memory
    }
}
