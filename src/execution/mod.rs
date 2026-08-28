//! Executing analyzed bodies.
//!
//! Everything this stage needs was decided during analysis: paths are resolved, method
//! and operator calls are bound to concrete functions, and every expression carries its
//! type. Execution walks [`FunctionBody`](crate::analysis::FunctionBody) /
//! [`ConstBody`](crate::analysis::ConstBody) and produces values; it never resolves a
//! name, searches for a method, or infers a type.

mod call;
mod cast;
mod control_flow;
mod memory;

pub use self::{
    call::{call_function2, evaluate_const2, execute_const_body2},
    cast::cast_value2,
    control_flow::{
        BreakRequest2, ContinueRequest, ExpressionOutput2, LoopOutcome2, ReturnRequest2,
        handle_loop_iteration2,
    },
    memory::{Memory, MemoryLoad, MemoryRef, MemoryStore},
};

use {
    crate::{
        analysis::LocalBindingIdent,
        context::InterpreterContext,
        error::{Context, ErrorLevel, Result},
        type_::Type,
    },
    indexmap::IndexMap,
    std::ops::Range,
};

/// Locals of a single function or const invocation.
#[derive(Debug)]
pub struct CallFrame {
    /// Argument values of this invocation, in declaration order. Analysis turns every
    /// argument into a local initialized from its position.
    arguments2: Vec<MemoryRef>,
    stack_memory: MemoryRef,
    // TODO: reference
    /// `LocalBindingIdent` has identity semantics, so every binding site in the body
    /// gets an entry of its own: shadowed bindings and bindings in sibling blocks never
    /// collide, and a recursive call gets a fresh frame.
    locals_stack_memory: IndexMap<LocalBindingIdent, Range<usize>>,
}

impl CallFrame {
    pub fn new(
        stack_memory: MemoryRef,
        locals_stack_memory: IndexMap<LocalBindingIdent, Range<usize>>,
    ) -> Self {
        Self {
            arguments2: Vec::new(),
            stack_memory,
            locals_stack_memory,
        }
    }

    pub fn set_arguments2(&mut self, arguments: Vec<MemoryRef>) {
        self.arguments2 = arguments;
    }

    pub fn argument2(&self, position: usize) -> Result<&MemoryRef> {
        self.arguments2
            .get(position)
            .context(ErrorLevel::Detailed, "invalid argument position")
    }

    pub fn local_memory(&self, ident: &LocalBindingIdent) -> Result<MemoryRef> {
        let range = self
            .locals_stack_memory
            .get(ident)
            .context(ErrorLevel::Detailed, "unknown local binding")?;
        self.stack_memory.slice(range.clone())
    }
}

#[derive(Debug)]
pub struct ExecutionContext<'a, 'b> {
    pub interpreter: &'a InterpreterContext,
    pub frame: &'b mut CallFrame,
    pub error_level: ErrorLevel,
    pub self_stack_frame_slice: Option<Range<usize>>,
    pub self_type: Option<&'a Type>,
}

impl ExecutionContext<'_, '_> {
    pub fn reborrow(&mut self) -> ExecutionContext<'_, '_> {
        ExecutionContext {
            interpreter: self.interpreter,
            frame: self.frame,
            error_level: self.error_level,
            self_stack_frame_slice: self.self_stack_frame_slice.clone(),
            self_type: self.self_type,
        }
    }

    pub fn self_stack_memory(&self) -> Result<MemoryRef> {
        let range = self
            .self_stack_frame_slice
            .clone()
            .context(ErrorLevel::Detailed, "self_stack_space is not provided")?;
        self.frame.stack_memory.slice(range)
    }
}
