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
    call::{call_function, evaluate_const, execute_const_body},
    cast::cast_value,
    control_flow::{
        BreakRequest, ContinueRequest, ExpressionOutput, Label, LoopOutcome, ReturnRequest,
        handle_loop_iteration,
    },
    memory::{Memory, MemoryLoad, MemoryRef, MemoryStore},
};

use {
    crate::{
        analysis::LocalBindingIdent,
        context::StdoutSink,
        error::{Context, ErrorLevel, Result},
        scopes::Definitions,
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
    arguments: Vec<MemoryRef>,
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
            arguments: Vec::new(),
            stack_memory,
            locals_stack_memory,
        }
    }

    // The lowered body copies arguments into their locals instead.
    #[allow(dead_code)]
    pub fn set_arguments(&mut self, arguments: Vec<MemoryRef>) {
        self.arguments = arguments;
    }

    pub fn argument(&self, position: usize) -> Result<&MemoryRef> {
        self.arguments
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
    pub interpreter: Definitions<'a>,
    /// Where `println!` writes, or `None` if this execution may not print.
    ///
    /// Const evaluation gets `None`: a const must not have side effects, and it can run
    /// during item type resolution, long before the program does. Calls propagate the
    /// field, so a function reached from a const body cannot print either.
    pub stdout: Option<&'a StdoutSink>,
    pub frame: &'b mut CallFrame,
    pub error_level: ErrorLevel,
    pub self_stack_frame_slice: Option<Range<usize>>,
    pub self_type: Option<&'a Type>,
}

impl<'a> ExecutionContext<'a, '_> {
    pub fn reborrow(&mut self) -> ExecutionContext<'_, '_> {
        ExecutionContext {
            interpreter: self.interpreter,
            stdout: self.stdout,
            frame: self.frame,
            error_level: self.error_level,
            self_stack_frame_slice: self.self_stack_frame_slice.clone(),
            self_type: self.self_type,
        }
    }

    /// Memory this execution allocates from and loads references through.
    ///
    /// There is one [`Memory`] per interpreter and every execution shares it, including
    /// const evaluation that runs before the program does (enum discriminants today,
    /// const generics later) -- a value produced by one stage stays addressable in the
    /// next. It comes from [`Definitions`] because being able to run code is exactly
    /// what that handle grants.
    pub fn memory(&self) -> &'a Memory {
        self.interpreter.memory
    }

    pub fn self_stack_memory(&self) -> Result<MemoryRef> {
        let range = self
            .self_stack_frame_slice
            .clone()
            .context(ErrorLevel::Detailed, "self_stack_space is not provided")?;
        self.frame.stack_memory.slice(range)
    }
}
