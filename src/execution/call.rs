//! Calling analyzed functions and evaluating analyzed consts.

use {
    crate::{
        analysis::ConstBody,
        bail,
        builtins::{
            BuiltinFunctionArgument, BuiltinFunctionArgument2, BuiltinFunctionInput,
            BuiltinFunctionInput2,
        },
        context::InterpreterContext,
        definitions::{ConstDefinition, FunctionDefinition, FunctionImplementation},
        error::{Error, ErrorId, ErrorLevel, Result},
        execution::{CallFrame, ExecutionContext, ExpressionOutput, ExpressionOutput2, MemoryRef},
        value::{EnumValue, FieldsValueKind, StructValue, ValueBox},
    },
    proc_macro2::Span,
    std::borrow::Cow,
};

pub fn call_function(
    context: &mut ExecutionContext<'_, '_>,
    function: &FunctionDefinition,
    arguments: Vec<(Cow<'_, Span>, ValueBox)>,
    span: &Span,
) -> Result<ValueBox> {
    if let Some(generics) = function.impl_or_trait_params() {
        generics.ensure_all_set(span, context.error_level)?;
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
    for ((argument_span, argument), expected_type) in
        arguments.iter().zip(function.fn_type().arguments())
    {
        if argument.type_() != expected_type {
            bail!(Error::new(
                ErrorId::TypeMismatch,
                &**argument_span,
                format!(
                    "type mismatch: expected `{}`, provided `{}`",
                    expected_type,
                    argument.type_()
                ),
                "type mismatch",
                context.error_level,
            ));
        }
    }

    if let Some(builtin) = function.builtin() {
        let input = BuiltinFunctionInput {
            generic_arguments: function.type_params().values(),
            arguments: arguments
                .into_iter()
                .map(|(span, value)| BuiltinFunctionArgument { span, value })
                .collect(),
            call_span: span,
            context: context.reborrow(),
        };
        return builtin(input);
    }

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
                .interpreter
                .memory
                .allocate(stack_frame_size_info.stack_frame_size, 1)?;
            let mut frame = CallFrame::new(stack_memory, stack_frame_size_info.locals.clone());
            frame.set_arguments(arguments.into_iter().map(|(_span, value)| value).collect());
            let mut context = ExecutionContext {
                interpreter: context.interpreter,
                frame: &mut frame,
                error_level: context.error_level,
                self_stack_frame_slice: None,
                self_type: None,
            };

            match body.execute(&mut context)? {
                ExpressionOutput::Value(value) => Ok(value),
                ExpressionOutput::Break(request) => {
                    Err(request.break_outside_loop_error(context.error_level))
                }
                ExpressionOutput::Continue(request) => {
                    Err(request.continue_outside_loop_error(context.error_level))
                }
                ExpressionOutput::Return(request) => {
                    Ok(request.value.unwrap_or_else(ValueBox::unit))
                }
            }
        }
        FunctionImplementation::VariantConstructor(variant) => {
            let fields = arguments.into_iter().map(|(_span, value)| value).collect();
            variant
                .enum_()
                .type_params()
                .ensure_all_set(span, context.error_level)?;
            Ok(ValueBox::new(EnumValue::new_validated(
                variant.clone(),
                FieldsValueKind::Unnamed(fields),
            )))
        }
        FunctionImplementation::StructConstructor(struct_) => {
            let fields = arguments.into_iter().map(|(_span, value)| value).collect();
            struct_
                .type_params()
                .ensure_all_set(span, context.error_level)?;
            Ok(ValueBox::new(StructValue::new_validated(
                struct_.clone(),
                FieldsValueKind::Unnamed(fields),
            )))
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

pub fn call_function2(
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

    if let Some(builtin) = function.builtin2() {
        let input = BuiltinFunctionInput2 {
            generic_arguments: function.type_params().values(),
            arguments: arguments
                .into_iter()
                .map(|(span, value)| BuiltinFunctionArgument2 { span, value })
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
                .interpreter
                .memory
                .allocate(stack_frame_size_info.stack_frame_size, 1)?;
            let mut frame = CallFrame::new(stack_memory, stack_frame_size_info.locals.clone());
            frame.set_arguments2(arguments);
            let mut context = ExecutionContext {
                interpreter: context.interpreter,
                frame: &mut frame,
                error_level: context.error_level,
                self_stack_frame_slice: None,
                self_type: None,
            };

            let value = match body.execute2(&mut context)? {
                ExpressionOutput2::Value(value) => value,
                ExpressionOutput2::Break(request) => {
                    bail!(request.break_outside_loop_error(context.error_level));
                }
                ExpressionOutput2::Continue(request) => {
                    bail!(request.continue_outside_loop_error(context.error_level));
                }
                ExpressionOutput2::Return(request) => {
                    request.value.unwrap_or_else(MemoryRef::empty)
                }
            };
            // Note: `value` is likely stored within the function's stack frame
            // that will be destroyed when we exit this block. Thus, we have to
            // copy it to the output memory.
            output_memory.set_from(&value)?;
            Ok(output_memory.clone())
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
    span: &Span,
) -> Result<ValueBox> {
    if let Some(generics) = definition.impl_or_trait_params() {
        generics.ensure_all_set(span, context.error_level)?;
    }
    let body = definition.analyzed_body(context.interpreter, context.error_level)?;
    execute_const_body(context.interpreter, &body, context.error_level)
}

pub fn evaluate_const2(
    context: &mut ExecutionContext<'_, '_>,
    definition: &ConstDefinition,
    output_memory: &MemoryRef,
    span: &Span,
) -> Result<MemoryRef> {
    if let Some(generics) = definition.impl_or_trait_params() {
        generics.ensure_all_set(span, context.error_level)?;
    }
    let body = definition.analyzed_body(context.interpreter, context.error_level)?;
    execute_const_body2(
        context.interpreter,
        &body,
        output_memory,
        context.error_level,
    )
}
/// Evaluate an analyzed const body in a frame of its own.
pub fn execute_const_body(
    interpreter: &InterpreterContext,
    body: &ConstBody,
    error_level: ErrorLevel,
) -> Result<ValueBox> {
    let stack_frame_size_info = body.stack_frame_size_info()?;
    let stack_memory = interpreter
        .memory
        .allocate(stack_frame_size_info.stack_frame_size, 1)?;
    let mut frame = CallFrame::new(stack_memory, stack_frame_size_info.locals.clone());
    let mut context = ExecutionContext {
        interpreter,
        frame: &mut frame,
        error_level,
        self_stack_frame_slice: None,
        self_type: None,
    };
    match body.execute(&mut context)? {
        ExpressionOutput::Value(value) => Ok(value),
        ExpressionOutput::Break(request) => Err(request.break_outside_loop_error(error_level)),
        ExpressionOutput::Continue(request) => {
            Err(request.continue_outside_loop_error(error_level))
        }
        ExpressionOutput::Return(request) => Err(request.return_outside_fn_error(error_level)),
    }
}

/// Evaluate an analyzed const body in a frame of its own.
pub fn execute_const_body2(
    interpreter: &InterpreterContext,
    body: &ConstBody,
    output_memory: &MemoryRef,
    error_level: ErrorLevel,
) -> Result<MemoryRef> {
    let stack_frame_size_info = body.stack_frame_size_info()?;
    let stack_memory = interpreter
        .memory
        .allocate(stack_frame_size_info.stack_frame_size, 1)?;
    let mut frame = CallFrame::new(stack_memory, stack_frame_size_info.locals.clone());
    let mut context = ExecutionContext {
        interpreter,
        frame: &mut frame,
        error_level,
        self_stack_frame_slice: None,
        self_type: None,
    };
    match body.execute2(&mut context)? {
        ExpressionOutput2::Value(value) => {
            output_memory.set_from(&value)?;
            Ok(output_memory.clone())
        }
        ExpressionOutput2::Break(request) => Err(request.break_outside_loop_error(error_level)),
        ExpressionOutput2::Continue(request) => {
            Err(request.continue_outside_loop_error(error_level))
        }
        ExpressionOutput2::Return(request) => Err(request.return_outside_fn_error(error_level)),
    }
}
