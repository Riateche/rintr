//! Calling analyzed functions and evaluating analyzed consts.

use {
    crate::{
        bail,
        builtins::{BuiltinFunctionArgument, BuiltinFunctionInput},
        context::StdoutSink,
        definitions::{FunctionDefinition, FunctionImplementation, lifetime_param_count},
        ensure,
        error::{Context, Error, ErrorId, ErrorLevel, Result, WithErrSpan},
        execution::{
            CallFrame, CallerLocation, ExecutionContext, InitFlags, MemoryRef, Stack,
            execute_drop_code, with_execution_stack,
        },
        packages::Definitions,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::borrow::Cow,
};

/// Run an interpreted program's entry point -- `main`, or one `#[test]` function.
pub fn call_main_function(
    definitions: Definitions<'_>,
    stdout: &StdoutSink,
    function: &FunctionDefinition,
) -> Result<()> {
    // Set up a thread with a stack deep enough to recurse on.
    with_execution_stack(|| call_main_function_inner(definitions, stdout, function))?
}

fn call_main_function_inner(
    interpreter: Definitions<'_>,
    stdout: &StdoutSink,
    function: &FunctionDefinition,
) -> Result<()> {
    let locals_stack_memory = IndexMap::new();
    let local_types = IndexMap::new();
    let flags = InitFlags::default();
    let mut stack = Stack::new(interpreter.memory, interpreter.stack_config)?;
    // The first `CallFrame` is always empty. `Body::execute` builds the real one
    // from the body's own locals.
    let mut frame = CallFrame::new(
        stack.empty_frame_memory()?,
        &locals_stack_memory,
        &local_types,
        &flags,
        0..0,
        CallerLocation::entrypoint(function.ident().span().clone()),
    );
    let mut execution_context = ExecutionContext {
        definitions: interpreter,
        stdout: Some(stdout),
        frame: &mut frame,
        stack: &mut stack,
        error_level: ErrorLevel::Detailed,
    };
    // There is nowhere to put what an entry point returns, which is fine for `()` only.
    ensure!(
        function.fn_type().return_type() == &Type::UNIT,
        ErrorLevel::Detailed,
        "an entry point must return `()`"
    );
    call_function(
        &mut execution_context,
        function,
        Vec::new(),
        &MemoryRef::unit(),
        function.ident().span(),
        None,
    )?;
    Ok(())
}

/// Call `function`, leaving its result in `output_memory`.
///
/// `span` is what the call's own diagnostics point at. `call_site` is what the callee reports
/// through `Location::caller()` -- the callee path, or the method name for a call written as
/// `a.b()` -- and falls back to `span` where there is no call expression to read it from.
pub fn call_function(
    context: &mut ExecutionContext<'_, '_>,
    function: &FunctionDefinition,
    arguments: Vec<(Cow<'_, Span>, MemoryRef)>,
    output_memory: &MemoryRef,
    span: &Span,
    call_site: Option<&Span>,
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
        // A builtin is given the type and const arguments. The lifetimes come before them.
        let params = function.params();
        let lifetime_count = lifetime_param_count(params.params());
        let input = BuiltinFunctionInput {
            params: params.values().get(lifetime_count..).unwrap_or_default(),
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
        FunctionImplementation::Regular(_) | FunctionImplementation::Closure(_) => {
            if let FunctionImplementation::Regular(input) = function.implementation()
                && !input.has_body()
            {
                // Substitution replaces a trait item with the implementation's item as
                // soon as `Self` is known, so anything left without a body here was
                // never resolved to an implementation.
                bail!(Error::new(
                    ErrorId::Internal,
                    input.ident()?,
                    format!(
                        "`{}` was not resolved to an implementation",
                        function.ident()
                    ),
                    "unresolved trait item",
                    context.error_level,
                ));
            }
            // Decided here, where both the calling frame and the callee are in hand: a
            // `#[track_caller]` caller hands on the location it was given, so the original
            // caller is what the callee reports; anyone else reports this call site.
            let caller_location = context
                .frame
                .caller_location()
                .for_call(call_site.unwrap_or(span), function.is_track_caller());
            let body = function.lowered_body(context.definitions, context.error_level)?;
            body.execute(context, &arguments, output_memory, caller_location)?;
            Ok(output_memory.clone())
        }
        FunctionImplementation::VariantConstructor(variant) => {
            variant.construct_fn_like_value(&arguments, output_memory, context.definitions)
        }
        FunctionImplementation::StructConstructor(definition) => {
            // At the layout's offsets, so a tuple struct's arguments land where its fields
            // are rather than end to end, and the padding between them stays uninitialized.
            let layout = Type::Struct(definition.as_type()).memory_layout(context.definitions)?;
            let fields_layout = layout
                .kind
                .as_struct_or_tuple()
                .context(context.error_level, "struct memory layout kind mismatch")?;
            for (field, argument) in fields_layout.fields.iter().zip(&arguments) {
                let size = field
                    .layout
                    .size
                    .context(context.error_level, "unsized field in struct constructor")?;
                output_memory
                    .slice(field.offset..field.offset + size)?
                    .set_from(argument)?;
            }
            Ok(output_memory.clone())
        }
        FunctionImplementation::DropCode(type_) => {
            execute_drop_code(context, type_, &arguments[0], span)?;
            Ok(output_memory.clone())
        }
        FunctionImplementation::Foreign(item) => {
            bail!(Error::new(
                ErrorId::Unsupported,
                &item.sig,
                format!(
                    "unsupported extern function: `{}`",
                    function.fn_scope_path()
                ),
                "no implementation available for this extern function",
                context.error_level,
            ));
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
