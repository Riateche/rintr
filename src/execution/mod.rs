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
mod control_flow2;
mod memory;

pub use self::{
    call::{
        call_function, call_function2, evaluate_const, evaluate_const2, execute_const_body,
        execute_const_body2,
    },
    cast::{cast_value, cast_value2},
    control_flow::{
        BreakRequest, ContinueRequest, ExpressionOutput, LoopOutcome, ReturnRequest,
        handle_loop_iteration,
    },
    control_flow2::{
        BreakRequest2, ExpressionOutput2, LoopOutcome2, ReturnRequest2, handle_loop_iteration2,
    },
    memory::{Memory, MemoryLoad, MemoryRef, MemoryStore},
};

use {
    crate::{
        analysis::LocalBindingIdent,
        context::InterpreterContext,
        error::{Context, Error, ErrorId, ErrorLevel, Result},
        type_::Type,
        value::ValueBox,
    },
    indexmap::IndexMap,
    std::ops::Range,
    syn::spanned::Spanned,
};

/// Locals of a single function or const invocation.
#[derive(Debug)]
pub struct CallFrame {
    /// `LocalBindingIdent` has identity semantics, so every binding site in the body
    /// gets an entry of its own: shadowed bindings and bindings in sibling blocks never
    /// collide, and a recursive call gets a fresh frame.
    locals: IndexMap<LocalBindingIdent, ValueBox>,
    /// Values kept alive until the end of the current statement, so that a reference
    /// taken to a temporary stays valid for as long as the statement needs it.
    temporaries: Vec<ValueBox>,
    /// Argument values of this invocation, in declaration order. Analysis turns every
    /// argument into a local initialized from its position.
    arguments: Vec<ValueBox>,

    arguments2: Vec<MemoryRef>,
    stack_memory: MemoryRef,
    // TODO: reference
    locals_stack_memory: IndexMap<LocalBindingIdent, Range<usize>>,
}

impl CallFrame {
    pub fn new(
        stack_memory: MemoryRef,
        locals_stack_memory: IndexMap<LocalBindingIdent, Range<usize>>,
    ) -> Self {
        Self {
            locals: IndexMap::new(),
            temporaries: Vec::new(),
            arguments: Vec::new(),
            arguments2: Vec::new(),
            stack_memory,
            locals_stack_memory,
        }
    }

    pub fn set_arguments(&mut self, arguments: Vec<ValueBox>) {
        self.arguments = arguments;
    }

    pub fn set_arguments2(&mut self, arguments: Vec<MemoryRef>) {
        self.arguments2 = arguments;
    }

    pub fn argument(&self, position: usize) -> Result<&ValueBox> {
        self.arguments
            .get(position)
            .context(ErrorLevel::Detailed, "invalid argument position")
    }

    pub fn argument2(&self, position: usize) -> Result<&MemoryRef> {
        self.arguments2
            .get(position)
            .context(ErrorLevel::Detailed, "invalid argument position")
    }

    pub fn set_local(&mut self, ident: LocalBindingIdent, value: ValueBox) {
        self.locals.insert(ident, value);
    }

    pub fn local(&self, ident: &LocalBindingIdent) -> Result<&ValueBox> {
        // Analysis records every binding in `FunctionBody::locals`, so a miss here means
        // the body was executed in a state analysis never produced.
        self.locals
            .get(ident)
            .context(ErrorLevel::Detailed, "local binding has no value")
    }

    pub fn local_memory(&self, ident: &LocalBindingIdent) -> Result<MemoryRef> {
        let range = self
            .locals_stack_memory
            .get(ident)
            .context(ErrorLevel::Detailed, "unknown local binding")?;
        self.stack_memory.slice(range.clone())
    }

    /// Forget a binding, releasing the value the frame was keeping alive.
    pub fn remove_local(&mut self, ident: &LocalBindingIdent) {
        self.locals.shift_remove(ident);
    }

    pub fn extend_lifetime_until_end_of_statement(&mut self, value: ValueBox) {
        self.temporaries.push(value);
    }

    pub fn on_end_of_statement(&mut self) {
        self.temporaries.clear();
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

pub fn bool_value(value: &ValueBox, span: &impl Spanned, error_level: ErrorLevel) -> Result<bool> {
    value
        .with(span, |value| value.downcast_ref::<bool>().copied())?
        .ok_or_else(|| {
            Error::new(
                ErrorId::TypeMismatch,
                span,
                format!(
                    "type mismatch: expected `{}`, provided `{}`",
                    Type::BOOL,
                    value.type_()
                ),
                "type mismatch",
                error_level,
            )
        })
}
