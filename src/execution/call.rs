//! Calling analyzed functions and evaluating analyzed consts.

use {
    crate::{
        analysis::ConstBody,
        bail,
        builtins::{BuiltinFunctionArgument, BuiltinFunctionInput},
        context::InterpreterContext,
        definitions::{ConstDefinition, FunctionDefinition, FunctionImplementation},
        error::{Error, ErrorId, ErrorLevel, Result},
        execution::{CallFrame, ExecutionContext, ExpressionOutput, Memory, MemoryRef},
    },
    proc_macro2::Span,
    std::borrow::Cow,
};

pub fn call_function(
    context: &mut ExecutionContext<'_, '_>,
    function: &FunctionDefinition,
    arguments: Vec<(Cow<'_, Span>, MemoryRef)>,
    output_memory: &MemoryRef,
    span: &Span,
) -> Result<MemoryRef> {
    if let Some(params) = function.impl_or_trait_params() {
        params.ensure_all_set(span, context.error_level)?;
    }
    function
        .type_params()
        .ensure_all_set(span, context.error_level)?;

    // Analysis checks call sites, so a mismatch here means the caller built the
    // argument list by hand (a builtin or an operator dispatch).
    if arguments.len() != function.fn_type().arguments().len() {
        bail!(Error::new(
            ErrorId::InvalidNumberOfArguments,
            span,
            format!(
                "invalid number of arguments: expected {}, provided {}",
                function.fn_type().arguments().len(),
                arguments.len()
            ),
            "invalid number of arguments",
            context.error_level,
        ));
    }

    if let Some(builtin) = function.builtin() {
        let input = BuiltinFunctionInput {
            generic_arguments: function.type_params().values(),
            arguments: arguments
                .into_iter()
                .map(|(span, value)| BuiltinFunctionArgument { span, value })
                .collect(),
            output_memory,
            call_span: span,
            context: context.reborrow(),
        };
        return builtin(input);
    }

    let arguments = arguments.into_iter().map(|(_span, value)| value).collect();

    match function.implementation() {
        FunctionImplementation::Regular(input, _) => {
            if !input.has_body() {
                // Substitution replaces a trait item with the implementation's item as
                // soon as `Self` is known, so anything left without a body here was
                // never resolved to an implementation.
                bail!(Error::new(
                    ErrorId::Internal,
                    input.ident(),
                    format!(
                        "`{}` was not resolved to an implementation",
                        function.ident()
                    ),
                    "unresolved trait item",
                    context.error_level,
                ));
            }
            let body = function.analyzed_body(context.interpreter, context.error_level)?;

            // A call gets a frame of its own: analysis turned every argument into a
            // local initialized from its position, so binding them is the body's job.
            let stack_frame_size_info = body.stack_frame_size_info()?;
            let stack_memory = context
                .memory
                .allocate(stack_frame_size_info.stack_frame_size, 1)?;
            let mut frame = CallFrame::new(stack_memory, stack_frame_size_info.locals.clone());
            frame.set_arguments(arguments);
            let mut context = ExecutionContext {
                interpreter: context.interpreter,
                memory: context.memory,
                stdout: context.stdout,
                frame: &mut frame,
                error_level: context.error_level,
                self_stack_frame_slice: None,
                self_type: None,
            };

            match body.execute(&mut context, output_memory)? {
                ExpressionOutput::Value(value) => Ok(value),
                ExpressionOutput::Break(request) => {
                    bail!(request.break_outside_loop_error(context.error_level));
                }
                ExpressionOutput::Continue(request) => {
                    bail!(request.continue_outside_loop_error(context.error_level));
                }
                ExpressionOutput::Return(request) => {
                    Ok(request.value.unwrap_or_else(MemoryRef::empty))
                }
            }
        }
        FunctionImplementation::VariantConstructor(variant) => {
            variant.construct_fn_like_value(&arguments, output_memory)
        }
        FunctionImplementation::StructConstructor(_) => {
            output_memory.set_from_multiple(&arguments)?;
            Ok(output_memory.clone())
        }
        FunctionImplementation::NoBody(item) => {
            bail!(Error::new(
                ErrorId::Unsupported,
                &item.sig,
                format!(
                    "unsupported intrinsic function: `{}`",
                    function.fn_scope_path()
                ),
                "cannot call a function without a body",
                context.error_level,
            ));
        }
    }
}

pub fn evaluate_const(
    context: &mut ExecutionContext<'_, '_>,
    definition: &ConstDefinition,
    output_memory: &MemoryRef,
    span: &Span,
) -> Result<MemoryRef> {
    if let Some(generics) = definition.impl_or_trait_params() {
        generics.ensure_all_set(span, context.error_level)?;
    }
    let body = definition.analyzed_body(context.interpreter, context.error_level)?;
    execute_const_body(
        context.interpreter,
        context.memory,
        &body,
        output_memory,
        context.error_level,
    )
}

/// Evaluate an analyzed const body in a frame of its own.
///
/// Callers pass the interpreter's [`Memory`] -- const evaluation and execution share one,
/// so a const evaluated during item resolution leaves its values addressable later.
pub fn execute_const_body(
    interpreter: &InterpreterContext,
    memory: &Memory,
    body: &ConstBody,
    output_memory: &MemoryRef,
    error_level: ErrorLevel,
) -> Result<MemoryRef> {
    let stack_frame_size_info = body.stack_frame_size_info()?;
    let stack_memory = memory.allocate(stack_frame_size_info.stack_frame_size, 1)?;
    let mut frame = CallFrame::new(stack_memory, stack_frame_size_info.locals.clone());
    let mut context = ExecutionContext {
        interpreter,
        memory,
        // Const evaluation never prints -- see `ExecutionContext::stdout`.
        stdout: None,
        frame: &mut frame,
        error_level,
        self_stack_frame_slice: None,
        self_type: None,
    };
    match body.execute(&mut context)? {
        ExpressionOutput::Value(value) => {
            output_memory.set_from(&value)?;
            Ok(output_memory.clone())
        }
        ExpressionOutput::Break(request) => Err(request.break_outside_loop_error(error_level)),
        ExpressionOutput::Continue(request) => {
            Err(request.continue_outside_loop_error(error_level))
        }
        ExpressionOutput::Return(request) => Err(request.return_outside_fn_error(error_level)),
    }
}
