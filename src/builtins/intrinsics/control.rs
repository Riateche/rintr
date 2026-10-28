//! Intrinsics that steer how `core` compiles rather than computing a value.

use {
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result, bail,
        builtins::{BuiltinFunctionInput, intrinsics::dispatch::type_param, override_fn},
        context::InterpreterContext,
        ensure,
        error::undefined_behavior_spanless,
        execution::{MemoryRef, call_function},
        type_::Type,
    },
    itertools::Itertools,
};

pub fn override_control_intrinsics(
    context: &mut InterpreterContext,
    overflow_checks: bool,
    ub_checks: bool,
) -> Result<()> {
    // `core` reaches this through both of its gates: `check_language_ub` ends in
    // `&& intrinsics::ub_checks()`, and `check_library_ub` is a re-export of it. Left to its
    // own source the intrinsic would fall back to a body of `{ true }`.
    override_fn(context, "core::intrinsics::ub_checks", move |input| {
        input.ensure_arg_count(0, 0)?;
        input.output_memory.store_and_clone::<bool>(&ub_checks)
    })?;
    // The same shape of bug, one gate over: the intrinsic is written as
    // `cfg!(debug_assertions)`, which was resolved when `core` was bundled, so left to its
    // own source it answers for the bundler rather than for the program being run.
    // TODO: revisit this once we support `cfg!` in the interpreter.
    override_fn(context, "core::intrinsics::overflow_checks", move |input| {
        input.ensure_arg_count(0, 0)?;
        input
            .output_memory
            .store_and_clone::<bool>(&overflow_checks)
    })?;
    override_fn(
        context,
        "core::intrinsics::const_eval_select",
        const_eval_select,
    )?;

    // `black_box` is opaque to the optimizer and transparent to the value, and there is no
    // optimizer here -- so it is the identity.
    override_fn(context, "core::intrinsics::black_box", |input| {
        input.ensure_arg_count(1, 1)?;
        input.output_memory.set_from(&input.arguments[0].value)?;
        Ok(input.output_memory.clone())
    })?;
    // `forget` takes its argument by value and then does not drop it, which is the whole
    // point: the call site already marked the moved-from place uninitialized, so doing
    // nothing here is what leaks the value.
    override_fn(context, "core::intrinsics::forget", |input| {
        input.ensure_arg_count(1, 1)?;
        Ok(MemoryRef::empty())
    })?;
    // `hint::unreachable_unchecked`, which promises control never arrives.
    override_fn(context, "core::intrinsics::unreachable", |input| {
        input.ensure_arg_count(0, 0)?;
        bail!(undefined_behavior_spanless(
            "entered unreachable code",
            input.context.error_level,
        ))
    })?;
    Ok(())
}

fn const_eval_select(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(4, 3)?;
    let args_type = type_param(&input, 0)?.as_tuple().context(
        ErrorLevel::Detailed,
        "invalid argument type: args is not tuple",
    )?;
    let args = &input.arguments[0].value;
    let _called_in_const = &input.arguments[1];
    let called_at_rt = &input.arguments[2].value;

    let args_layout = Type::Tuple(args_type.clone()).memory_layout(input.context.definitions)?;
    let fields_layout = args_layout
        .kind
        .as_struct_or_tuple()
        .context(ErrorLevel::Detailed, "tuple memory layout kind mismatch")?;
    let mut split_args = Vec::with_capacity(fields_layout.fields.len());
    for field in &fields_layout.fields {
        let size = field.layout.size.context(
            ErrorLevel::Detailed,
            "unsized argument to const_eval_select",
        )?;
        split_args.push(args.slice(field.offset..field.offset + size)?);
    }

    let called_at_rt = called_at_rt.load_fn(input.context.memory())?;
    ensure!(
        split_args.len() == called_at_rt.fn_type().arguments().len(),
        Error::new(
            ErrorId::InvalidNumberOfArguments,
            input.call_span,
            "const_eval_select arg count mismatch",
            "wrong number of arguments",
            ErrorLevel::Detailed,
        )
    );

    let args_span = input.arguments[0].span.clone();
    call_function(
        input.context,
        &called_at_rt,
        split_args
            .into_iter()
            .map(|value| (args_span.clone(), value))
            .collect_vec(),
        input.output_memory,
        input.call_span,
        None,
    )
}
