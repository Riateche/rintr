//! Executing analyzed bodies.
//!
//! Everything this stage needs was decided during analysis: paths are resolved, method
//! and operator calls are bound to concrete functions, and every expression carries its
//! type. Execution walks [`FunctionBody`](crate::analysis::FunctionBody) /
//! [`ConstBody`](crate::analysis::ConstBody) and produces values; it never resolves a
//! name, searches for a method, or infers a type.

mod call;

pub use self::call::{call_function, evaluate_const, execute_const_body};

use {
    crate::{
        analysis::LocalBindingIdent,
        context::InterpreterContext,
        error::{Context, ErrorLevel, Result},
        value::ValueBox,
    },
    indexmap::IndexMap,
};

/// Locals of a single function or const invocation.
#[derive(Debug, Default)]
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
}

impl CallFrame {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_arguments(&mut self, arguments: Vec<ValueBox>) {
        self.arguments = arguments;
    }

    pub fn argument(&self, position: usize) -> Result<&ValueBox> {
        self.arguments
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
}

impl ExecutionContext<'_, '_> {
    pub fn reborrow(&mut self) -> ExecutionContext<'_, '_> {
        ExecutionContext {
            interpreter: self.interpreter,
            frame: self.frame,
            error_level: self.error_level,
        }
    }
}
