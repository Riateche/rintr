//! Calling analyzed functions and evaluating analyzed consts.

use {
    crate::{
        bail,
        builtins::{BuiltinFunctionArgument, BuiltinFunctionInput},
        context::InterpreterContext,
        definitions::{Bounds, ConstDefinition, FunctionDefinition, FunctionImplementation},
        error::{Error, ErrorId, ErrorLevel, Result},
        executable,
        execution::{CallFrame, ExecutionContext, MemoryRef},
        scopes::Definitions,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::borrow::Cow,
};

pub fn call_main_function(
    context: &InterpreterContext,
    function: &FunctionDefinition,
) -> Result<()> {
    let locals_stack_memory = IndexMap::new();
    let local_types = IndexMap::new();
    let bounds = Bounds::empty();
    let mut execution_context = ExecutionContext {
        interpreter: context.definitions(),
        stdout: Some(&context.stdout),
        bounds: &bounds,
        frame: &mut CallFrame::new(
            context.memory.allocate(0, 1)?,
            &locals_stack_memory,
            &local_types,
        ),
        error_level: ErrorLevel::Detailed,
    };
    call_function(
        &mut execution_context,
        function,
        Vec::new(),
        &MemoryRef::empty(),
        function.ident().span(),
    )?;
    Ok(())
}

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
            context,
        };
        return builtin(input);
    }

    let arguments: Vec<MemoryRef> = arguments.into_iter().map(|(_span, value)| value).collect();

    match function.implementation() {
        FunctionImplementation::Regular(input) => {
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
            let body = function.lowered_body(context.interpreter, context.error_level)?;
            body.execute(context, &arguments, output_memory, span)?;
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

/// Evaluate a const into `output_memory`.
///
/// Const evaluation gets a frame of its own and no stdout: a const must not have side
/// effects, and it can run during item type resolution, long before the program does.
pub fn evaluate_const(
    context: &mut ExecutionContext<'_, '_>,
    definition: &ConstDefinition,
    output_memory: &MemoryRef,
    span: &Span,
) -> Result<MemoryRef> {
    if let Some(generics) = definition.impl_or_trait_params() {
        generics.ensure_all_set(span, context.error_level)?;
    }
    let body = definition.lowered_body(context.interpreter, context.error_level)?;
    execute_const_body(
        context.interpreter,
        &body,
        output_memory,
        context.error_level,
        span,
    )
}

/// Evaluate a lowered const body in a frame of its own.
///
/// Allocates from the interpreter's single [`Memory`](crate::execution::Memory), reached
/// through `interpreter` -- const evaluation and execution share one, so a const evaluated
/// during item resolution leaves its values addressable later.
pub fn execute_const_body(
    interpreter: Definitions<'_>,
    body: &executable::Body,
    output_memory: &MemoryRef,
    error_level: ErrorLevel,
    span: &Span,
) -> Result<MemoryRef> {
    let locals_stack_memory = IndexMap::new();
    let local_types = IndexMap::new();
    // The frame is a placeholder: `Body::execute` builds the real one from the body's own
    // locals. This one exists only because `ExecutionContext` needs a frame to borrow.
    let mut frame = CallFrame::new(MemoryRef::empty(), &locals_stack_memory, &local_types);
    let mut context = ExecutionContext {
        interpreter,
        // Const evaluation never prints -- see `ExecutionContext::stdout`.
        stdout: None,
        bounds: body.bounds(),
        frame: &mut frame,
        error_level,
    };
    body.execute_const(&mut context, output_memory, span)?;
    Ok(output_memory.clone())
}
