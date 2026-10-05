//! Calling analyzed functions and evaluating analyzed consts.

use {
    crate::{
        bail,
        builtins::{BuiltinFunctionArgument, BuiltinFunctionInput},
        context::InterpreterContext,
        definitions::{FunctionDefinition, FunctionImplementation},
        error::{Error, ErrorId, ErrorLevel, Result, WithErrSpan},
        execution::{
            CallFrame, ExecutionContext, InitFlags, MemoryRef, Stack, execute_drop_code,
            with_execution_stack,
        },
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::borrow::Cow,
};

/// Run an interpreted program's entry point -- `main`, or one `#[test]` function.
pub fn call_main_function(
    context: &InterpreterContext,
    function: &FunctionDefinition,
) -> Result<()> {
    // Set up a thread with a stack deep enough to recurse on.
    with_execution_stack(|| call_main_function_inner(context, function))?
}

fn call_main_function_inner(
    context: &InterpreterContext,
    function: &FunctionDefinition,
) -> Result<()> {
    let interpreter = context.definitions();
    let locals_stack_memory = IndexMap::new();
    let local_types = IndexMap::new();
    let flags = InitFlags::default();
    let mut stack = Stack::new(interpreter.memory, interpreter.stack_config)?;
    // The first `CallFrame` is always empty. `Body::execute` builds the real one
    // from the body's own locals.
    let mut frame = CallFrame::new(
        MemoryRef::empty(),
        &locals_stack_memory,
        &local_types,
        &flags,
        0..0,
    );
    let mut execution_context = ExecutionContext {
        definitions: interpreter,
        stdout: Some(&context.stdout),
        frame: &mut frame,
        stack: &mut stack,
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
        params
            .ensure_all_set(context.error_level)
            .or_err_span(span)?;
    }
    function
        .params()
        .ensure_all_set(context.error_level)
        .or_err_span(span)?;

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
            params: function.params().values(),
            fn_type: function.fn_type(),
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
            let body = function.lowered_body(context.definitions, context.error_level)?;
            body.execute(context, &arguments, output_memory)?;
            Ok(output_memory.clone())
        }
        FunctionImplementation::VariantConstructor(variant) => {
            variant.construct_fn_like_value(&arguments, output_memory, context.definitions)
        }
        FunctionImplementation::StructConstructor(_) => {
            output_memory.set_from_multiple(&arguments)?;
            Ok(output_memory.clone())
        }
        FunctionImplementation::DropCode(type_) => {
            execute_drop_code(context, type_, &arguments[0], span)?;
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
