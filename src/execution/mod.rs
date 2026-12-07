//! The representation execution runs on, and runtime support for executing lowered bodies.
//!
//! Analysis produces a tree that is still shaped like its own input: the same
//! [`Expression`](crate::analysis) nodes it started from, mutated in place until they happen
//! to be resolved. Nothing in that type says analysis finished, so execution is full of
//! "this should have been resolved" guards.
//!
//! This module is what analysis is lowered *to*. The narrowing is the point:
//!
//! * No inference variables. [`Body::new`] rejects them, so `Type::Unknown`, `Type::Infer`
//!   and the unknown numeric types cannot appear. Generic parameters still can -- a generic
//!   body is fully analysed while mentioning its own parameters, which are substituted per
//!   call site.
//! * No unresolved sugar. Method calls, indexing, arithmetic and comparison operators must
//!   have been promoted to calls during analysis; there is nothing here to represent them.
//!   Field access became a [`Projection`], so it has no "which kind of field?" question left.
//! * No sub-expressions in eagerly evaluated position. Every operand is a [`Place`].
//!   Conditionally evaluated positions -- `if` branches, the right side of `&&`, match arm
//!   bodies -- stay nested, because lifting them would evaluate what should have been skipped.
//! * Every value has a destination. [`Statement::Assign`] names it; nothing depends on a
//!   separate pass stamping byte ranges onto nodes.
//! * Drops are explicit: a scope names the locals it drops, and dropping one is a call to
//!   the [drop code](crate::definitions::FunctionImplementation::DropCode) of its type.
//!
//! This module also contains runtime implementation: memory, call frames, and casts.
//! Everything a body needs was decided by analysis and
//! lowering: paths are resolved, calls are bound to concrete functions, every value has a
//! place, and drops are explicit. Nothing here resolves a name or infers a type.

mod block;
mod body;
mod call;
mod call_frame;
mod cast;
mod const_;
mod context;
mod drop_code;
mod execute;
mod format;
mod frame_layout;
mod init_flags;
mod memory;
mod place;
mod rvalue;
mod stack;
mod statement;

pub use self::{
    block::Block,
    body::{Body, BodyKind, LocalDeclaration, WrittenType},
    call::{call_function, call_main_function},
    call_frame::{CallFrame, CallerLocation},
    cast::cast_value,
    const_::{
        const_address_in_execution_context, evaluate_const_in_execution_context,
        evaluate_const_with_tmp_stack, execute_const_body, static_address_in_execution_context,
    },
    context::ExecutionContext,
    drop_code::{call_drop_impl, execute_drop_code, find_drop_impl, find_drop_impl_fn},
    format::BodyDisplay,
    frame_layout::FrameLayout,
    init_flags::{InitFlagId, InitFlags, InitFlagsBuilder},
    memory::{Memory, MemoryLoad, MemoryRef, MemoryStore, OwnedMemoryBuffer},
    place::{Operand, Place, Projection, box_pointee, type_of_place},
    rvalue::{AggregateKind, BorrowKind, Callee, Rvalue},
    stack::{
        DEFAULT_MAX_CALL_DEPTH, DEFAULT_STACK_SIZE, Stack, StackConfig, StackFrame,
        with_execution_stack,
    },
    statement::{Arm, Guard, Statement},
};
