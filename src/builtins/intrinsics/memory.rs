//! Intrinsics that move bytes around through raw pointers.
//!
//! Volatile is not a distinction this interpreter can make: there is no device memory whose
//! accesses must not be reordered or elided, and nothing reorders or elides them anyway. So
//! `volatile` and `nontemporal` intrinsics are the same as their plain counterparts.
//!
//! What this memory model can and cannot catch: `Memory::load_ref` fails when no live
//! buffer holds the address, so a wholly dangling pointer is caught, and so is a byte count
//! that overflows. An access that stays inside the host buffer but leaves the logical Rust
//! allocation, a pointer into a buffer that has since been reused, and every provenance
//! rule are *not* modelled, so those stay undetected here.

use {
    crate::{
        Result,
        builtins::{
            BuiltinFunctionInput,
            intrinsics::dispatch::{ensure_or_ub, overlaps, pointed_memory, type_param},
            override_fn,
        },
        context::InterpreterContext,
        execution::MemoryRef,
        type_::{Type, load_pointee},
    },
    std::cmp::Ordering,
};

pub fn override_memory_intrinsics(context: &mut InterpreterContext) -> Result<()> {
    for (name, source_arg_index, destination_arg_index, nonoverlapping) in [
        ("copy", 0, 1, false),
        ("copy_nonoverlapping", 0, 1, true),
        ("volatile_copy_memory", 1, 0, false),
        ("volatile_copy_nonoverlapping_memory", 1, 0, true),
    ] {
        override_fn(
            context,
            &format!("core::intrinsics::{name}"),
            move |input| {
                copy(
                    input,
                    name,
                    source_arg_index,
                    destination_arg_index,
                    nonoverlapping,
                )
            },
        )?;
    }
    for name in ["write_bytes", "volatile_set_memory"] {
        override_fn(
            context,
            &format!("core::intrinsics::{name}"),
            move |input| write_bytes(input, name),
        )?;
    }
    for name in ["read_via_copy", "volatile_load", "unaligned_volatile_load"] {
        override_fn(
            context,
            &format!("core::intrinsics::{name}"),
            move |input| read(input, name),
        )?;
    }
    for name in [
        "write_via_move",
        "volatile_store",
        "unaligned_volatile_store",
        "nontemporal_store",
    ] {
        override_fn(
            context,
            &format!("core::intrinsics::{name}"),
            move |input| write(input, name),
        )?;
    }

    override_fn(context, "core::intrinsics::compare_bytes", compare_bytes)?;
    override_fn(context, "core::intrinsics::raw_eq", raw_eq)?;

    override_fn(context, "core::ptr::drop_in_place", drop_in_place)?;
    Ok(())
}

/// `compare_bytes(left, right, bytes)`: `memcmp`.
fn compare_bytes(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(0, 3)?;
    let count = input.arguments[2].value.load_value::<usize>()?;
    let name = "compare_bytes";
    let left = pointed_memory(
        &input.arguments[0].value,
        &Type::U8,
        count,
        name,
        input.context,
    )?;
    let right = pointed_memory(
        &input.arguments[1].value,
        &Type::U8,
        count,
        name,
        input.context,
    )?;
    let output: i32 = match left.compare_data(&right)? {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    };
    input.output_memory.store_and_clone(&output)
}

/// `raw_eq(a, b)`: whether two values of the same type have the same bytes.
///
/// Real Rust calls this undefined for a type with padding, because the padding bytes have
/// no value to compare. There is no padding here -- fields are packed -- but a value that
/// was never initialized still has nothing to compare, and `data_equals` reports that as a
/// failed read rather than as a UB error: the missing bytes are what went wrong.
fn raw_eq(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 2)?;
    let pointee = type_param(&input, 0)?;
    let name = "raw_eq";
    let left = pointed_memory(&input.arguments[0].value, pointee, 1, name, input.context)?;
    let right = pointed_memory(&input.arguments[1].value, pointee, 1, name, input.context)?;
    let output = left.data_equals(&right)?;
    input.output_memory.store_and_clone(&output)
}

/// `copy(src, dst, count)`: move `count` values from one place to another, optionally
/// checking `nonoverlapping` invariant.
fn copy(
    input: BuiltinFunctionInput<'_, '_, '_>,
    name: &str,
    source_arg_index: usize,
    destination_arg_index: usize,
    nonoverlapping: bool,
) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 3)?;
    let pointee = type_param(&input, 0)?;
    let count = input.arguments[2].value.load_value::<usize>()?;
    let source = pointed_memory(
        &input.arguments[source_arg_index].value,
        pointee,
        count,
        name,
        input.context,
    )?;
    let destination = pointed_memory(
        &input.arguments[destination_arg_index].value,
        pointee,
        count,
        name,
        input.context,
    )?;
    if nonoverlapping {
        ensure_or_ub!(
            !overlaps(&source, &destination),
            "the two ranges given to `{}` overlap",
            name
        );
    }
    destination.set_from(&source)?;
    Ok(MemoryRef::empty())
}

/// `write_bytes(dst, val, count)`: set every byte of `count` values to `val`.
fn write_bytes(input: BuiltinFunctionInput<'_, '_, '_>, name: &str) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 3)?;
    let pointee = type_param(&input, 0)?;
    let value = input.arguments[1].value.load_value::<u8>()?;
    let count = input.arguments[2].value.load_value::<usize>()?;
    let destination = pointed_memory(
        &input.arguments[0].value,
        pointee,
        count,
        name,
        input.context,
    )?;
    destination.fill(value)?;
    Ok(MemoryRef::empty())
}

/// `read_via_copy(ptr)`: the value behind the pointer, copied out.
///
/// A copy does not read the bytes it moves, so reading through a pointer to uninitialized
/// memory succeeds here and the value's first real use is what fails. That is deliberate --
/// see [`MemoryRef::set_from`] -- and is what lets `MaybeUninit` carry padding around.
fn read(input: BuiltinFunctionInput<'_, '_, '_>, name: &str) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 1)?;
    let pointee = type_param(&input, 0)?;
    let source = pointed_memory(&input.arguments[0].value, pointee, 1, name, input.context)?;
    input.output_memory.set_from(&source)?;
    Ok(input.output_memory.clone())
}

/// `write_via_move(ptr, value)`: put the value behind the pointer, dropping nothing.
fn write(input: BuiltinFunctionInput<'_, '_, '_>, name: &str) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 2)?;
    let pointee = type_param(&input, 0)?;
    let destination = pointed_memory(&input.arguments[0].value, pointee, 1, name, input.context)?;
    destination.set_from(&input.arguments[1].value)?;
    Ok(MemoryRef::empty())
}

/// `drop_in_place(to_drop)`: run the necessary drop actions for the value the pointer points at.
///
/// `core` declares it as a function that calls itself, so we have to override it.
fn drop_in_place(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 1)?;
    let target = type_param(&input, 0)?;
    // A pointer to a slice is wide, and following it yields the `[T; n]`,
    // which is what makes dropping the elements of a slice possible.
    let (memory, target) =
        load_pointee(&input.arguments[0].value, target, input.context.definitions)?;
    input
        .context
        .call_drop_code(&memory, &target, input.call_span)?;
    Ok(input.output_memory.clone())
}
