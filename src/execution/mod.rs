//! Runtime support for executing lowered bodies.
//!
//! The walk itself lives in [`crate::executable`]; this module is what it runs against --
//! memory, call frames, and casts. Everything a body needs was decided by analysis and
//! lowering: paths are resolved, calls are bound to concrete functions, every value has a
//! place, and drops are explicit. Nothing here resolves a name or infers a type.

mod call;
mod call_frame;
mod cast;
mod context;
mod control_flow;
mod memory;

pub use self::{
    call::{call_function, call_main_function, evaluate_const, execute_const_body},
    call_frame::{CallFrame, LocalState},
    cast::cast_value,
    context::ExecutionContext,
    control_flow::Label,
    memory::{Memory, MemoryLoad, MemoryRef, MemoryStore},
};
