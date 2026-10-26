//! Dispatch machinery shared by the intrinsic implementations.
//!
//! An intrinsic is generic over the primitive types, and a closure cannot be. Everything
//! here exists so that the dispatch on a generic argument is written once rather than once
//! per intrinsic: [`with_integer_type`] expands a body for every integer type, and the
//! `override_int_*` macros turn a one-expression body into a registered built-in.

use {
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result,
        builtins::BuiltinFunctionInput,
        definitions::ParameterValue,
        ensure,
        error::undefined_behavior_spanless,
        execution::{ExecutionContext, MemoryRef, MemoryStore},
        layout::FieldMemoryLayout,
        packages::Definitions,
        type_::{FloatType, IntegerType, NumericType, Type},
    },
    std::fmt::Display,
};

/// Run `$body` with the type alias `$T` bound to the host type `$type_` names.
///
/// Every arm is type-checked, so the body may use any method the integer primitives share
/// -- which is what lets a whole family of intrinsics be one expression. The arms must
/// agree on a type, so a body that produces a `$T` has to store it rather than yield it:
/// twelve different `$T`s are not one type.
macro_rules! with_integer_type {
    ($type_:expr, |$T:ident| $body:expr) => {
        match $type_ {
            $crate::type_::IntegerType::I8 => {
                type $T = i8;
                $body
            }
            $crate::type_::IntegerType::I16 => {
                type $T = i16;
                $body
            }
            $crate::type_::IntegerType::I32 => {
                type $T = i32;
                $body
            }
            $crate::type_::IntegerType::I64 => {
                type $T = i64;
                $body
            }
            $crate::type_::IntegerType::I128 => {
                type $T = i128;
                $body
            }
            $crate::type_::IntegerType::U8 => {
                type $T = u8;
                $body
            }
            $crate::type_::IntegerType::U16 => {
                type $T = u16;
                $body
            }
            $crate::type_::IntegerType::U32 => {
                type $T = u32;
                $body
            }
            $crate::type_::IntegerType::U64 => {
                type $T = u64;
                $body
            }
            $crate::type_::IntegerType::U128 => {
                type $T = u128;
                $body
            }
            $crate::type_::IntegerType::ISize => {
                type $T = isize;
                $body
            }
            $crate::type_::IntegerType::USize => {
                type $T = usize;
                $body
            }
        }
    };
}
pub(super) use with_integer_type;

/// Run `$body` with the type alias `$F` bound to the host type `$type_` names.
///
/// The counterpart of [`with_integer_type`] for the two float widths the host can compute
/// with. `f16` and `f128` are unstable and unsupported.
macro_rules! with_float_type {
    ($type_:expr, $name:expr, |$F:ident| $body:expr) => {
        match $type_ {
            $crate::type_::FloatType::F32 => {
                type $F = f32;
                $body
            }
            $crate::type_::FloatType::F64 => {
                type $F = f64;
                $body
            }
            $crate::type_::FloatType::F16 | $crate::type_::FloatType::F128 => {
                Err($crate::error::unsupported_spanless(
                    ::std::format_args!("`{}` for `{}`", $name, $type_),
                    $crate::ErrorLevel::Detailed,
                ))
            }
        }
    };
}
pub(super) use with_float_type;

/// Fail with [`ErrorId::UndefinedBehavior`] unless the intrinsic's precondition holds.
///
/// The error is spanless; [`override_fn`](crate::builtins::override_fn) hands every
/// built-in's error the call span on the way out, which is the only location worth
/// reporting here anyway.
macro_rules! ensure_or_ub {
    ($condition:expr, $($message:tt)*) => {
        $crate::ensure!(
            $condition,
            $crate::error::undefined_behavior_spanless(
                ::std::format_args!($($message)*),
                $crate::ErrorLevel::Detailed,
            )
        )
    };
}
pub(super) use ensure_or_ub;

/// Register `core::intrinsics::$name` as an integer-generic `fn(T) -> R`.
///
/// `$body` yields a `Result` of anything storable, so a plain operation and one that
/// detects undefined behaviour are written the same way.
macro_rules! override_int_unary {
    ($context:expr, $name:ident, |$x:ident: $T:ident| $body:expr) => {
        $crate::builtins::override_fn(
            $context,
            concat!("core::intrinsics::", stringify!($name)),
            |input| {
                input.ensure_arg_count(1, 1)?;
                let type_ = $crate::builtins::intrinsics::dispatch::integer_param(
                    &input,
                    0,
                    stringify!($name),
                )?;
                $crate::builtins::intrinsics::dispatch::with_integer_type!(type_, |$T| {
                    let $x = input.arguments[0].value.load_value::<$T>()?;
                    input.output_memory.store_and_clone(&($body)?)
                })
            },
        )?
    };
}
pub(super) use override_int_unary;

/// Register `core::intrinsics::$name` as an integer-generic `fn(T, T) -> R`.
macro_rules! override_int_binary {
    ($context:expr, $name:ident, |$a:ident, $b:ident: $T:ident| $body:expr) => {
        $crate::builtins::override_fn(
            $context,
            concat!("core::intrinsics::", stringify!($name)),
            |input| {
                input.ensure_arg_count(1, 2)?;
                let type_ = $crate::builtins::intrinsics::dispatch::integer_param(
                    &input,
                    0,
                    stringify!($name),
                )?;
                $crate::builtins::intrinsics::dispatch::with_integer_type!(type_, |$T| {
                    let $a = input.arguments[0].value.load_value::<$T>()?;
                    let $b = input.arguments[1].value.load_value::<$T>()?;
                    input.output_memory.store_and_clone(&($body)?)
                })
            },
        )?
    };
}
pub(super) use override_int_binary;

/// Register `core::intrinsics::$name` as an integer-generic `fn(T, T) -> (T, bool)`.
macro_rules! override_int_binary_pair {
    ($context:expr, $name:ident, |$a:ident, $b:ident: $T:ident| $body:expr) => {
        $crate::builtins::override_fn(
            $context,
            concat!("core::intrinsics::", stringify!($name)),
            |input| {
                input.ensure_arg_count(1, 2)?;
                let type_ = $crate::builtins::intrinsics::dispatch::integer_param(
                    &input,
                    0,
                    stringify!($name),
                )?;
                $crate::builtins::intrinsics::dispatch::with_integer_type!(type_, |$T| {
                    let $a = input.arguments[0].value.load_value::<$T>()?;
                    let $b = input.arguments[1].value.load_value::<$T>()?;
                    let (value, overflowed) = ($body)?;
                    $crate::builtins::intrinsics::dispatch::store_pair(
                        input.output_memory,
                        input.fn_type.return_type(),
                        &value,
                        &overflowed,
                        input.context.definitions,
                    )
                })
            },
        )?
    };
}
pub(super) use override_int_binary_pair;

/// Register `core::intrinsics::$name` as `fn(T, U) -> T`, with `U` an integer type of its
/// own -- the shift intrinsics, whose two generic arguments need not agree.
///
/// `$shift` binds to the amount as an `Option<u32>` produced by [`shift_amount`], so the
/// body only has to say what counts as in range for its own `$T`.
macro_rules! override_int_shift {
    ($context:expr, $name:ident, |$a:ident, $shift:ident: $T:ident| $body:expr) => {
        $crate::builtins::override_fn(
            $context,
            concat!("core::intrinsics::", stringify!($name)),
            |input| {
                input.ensure_arg_count(2, 2)?;
                let type_ = $crate::builtins::intrinsics::dispatch::integer_param(
                    &input,
                    0,
                    stringify!($name),
                )?;
                let shift_type = $crate::builtins::intrinsics::dispatch::integer_param(
                    &input,
                    1,
                    stringify!($name),
                )?;
                let $shift = $crate::builtins::intrinsics::dispatch::shift_amount(
                    &input.arguments[1].value,
                    shift_type,
                )?;
                $crate::builtins::intrinsics::dispatch::with_integer_type!(type_, |$T| {
                    let $a = input.arguments[0].value.load_value::<$T>()?;
                    input.output_memory.store_and_clone(&($body)?)
                })
            },
        )?
    };
}
pub(super) use override_int_shift;

/// Register `core::intrinsics::$name` as a float-generic `fn(F) -> R`.
macro_rules! override_float_unary {
    ($context:expr, $name:ident, |$x:ident: $F:ident| $body:expr) => {
        $crate::builtins::override_fn(
            $context,
            concat!("core::intrinsics::", stringify!($name)),
            |input| {
                input.ensure_arg_count(1, 1)?;
                let type_ = $crate::builtins::intrinsics::dispatch::float_param(
                    &input,
                    0,
                    stringify!($name),
                )?;
                $crate::builtins::intrinsics::dispatch::with_float_type!(
                    type_,
                    stringify!($name),
                    |$F| {
                        let $x = input.arguments[0].value.load_value::<$F>()?;
                        input.output_memory.store_and_clone(&($body)?)
                    }
                )
            },
        )?
    };
}
pub(super) use override_float_unary;

/// Register `core::intrinsics::$name` as a float-generic `fn(F, F) -> R`.
macro_rules! override_float_binary {
    ($context:expr, $name:ident, |$a:ident, $b:ident: $F:ident| $body:expr) => {
        $crate::builtins::override_fn(
            $context,
            concat!("core::intrinsics::", stringify!($name)),
            |input| {
                input.ensure_arg_count(1, 2)?;
                let type_ = $crate::builtins::intrinsics::dispatch::float_param(
                    &input,
                    0,
                    stringify!($name),
                )?;
                $crate::builtins::intrinsics::dispatch::with_float_type!(
                    type_,
                    stringify!($name),
                    |$F| {
                        let $a = input.arguments[0].value.load_value::<$F>()?;
                        let $b = input.arguments[1].value.load_value::<$F>()?;
                        input.output_memory.store_and_clone(&($body)?)
                    }
                )
            },
        )?
    };
}
pub(super) use override_float_binary;

/// Register `core::intrinsics::$base f32` and `core::intrinsics::$base f64` at once.
///
/// Most float intrinsics come as a pair naming the width in the symbol rather than in a
/// generic argument, and `$body` is expanded once per width: `|x| x.sqrt()` resolves to
/// `f32::sqrt` in one expansion and `f64::sqrt` in the other, so the two are one line here.
///
/// Every argument is the float itself. A pair that mixes in another type -- `powi`, whose
/// exponent is an `i32` -- names its widths through [`override_concrete_fn`] instead.
macro_rules! override_float_pair {
    ($context:expr, $base:literal, |$($arg:ident),+| $body:expr) => {
        $crate::builtins::intrinsics::dispatch::override_concrete_fn!(
            $context, concat!($base, "f32"), |$($arg: f32),+| $body
        );
        $crate::builtins::intrinsics::dispatch::override_concrete_fn!(
            $context, concat!($base, "f64"), |$($arg: f64),+| $body
        );
    };
}
pub(super) use override_float_pair;

/// Register `core::intrinsics::$name`, an intrinsic with no generic arguments.
///
/// Each argument is loaded at the type the pattern gives it, and the body's value is
/// stored. Unlike the generic families there is no dispatch to do, so the body is written
/// once against concrete types.
macro_rules! override_concrete_fn {
    ($context:expr, $name:expr, |$($arg:ident: $ty:ty),+| $body:expr) => {
        $crate::builtins::override_fn(
            $context,
            concat!("core::intrinsics::", $name),
            |input| {
                $crate::ensure!(
                    input.params.is_empty(),
                    $crate::ErrorLevel::Detailed,
                    "`{}` takes no generic arguments",
                    $name
                );
                // The slice pattern is what checks the argument count: it names one
                // binding per parameter the body declared.
                let [$($arg),+] = input.arguments.as_slice() else {
                    $crate::bail!(
                        $crate::ErrorLevel::Detailed,
                        "wrong number of arguments to `{}`",
                        $name
                    );
                };
                $(
                    let $arg = $arg.value.load_value::<$ty>()?;
                )+
                input.output_memory.store_and_clone(&($body))
            },
        )?
    };
}
pub(super) use override_concrete_fn;

/// The intrinsic's `index`-th generic argument, required to be a type.
pub fn type_param<'a>(
    input: &'a BuiltinFunctionInput<'_, '_, '_>,
    index: usize,
) -> Result<&'a Type> {
    input
        .params
        .get(index)
        .and_then(ParameterValue::as_type)
        .context(ErrorLevel::Detailed, "expected type parameter")
}

/// The intrinsic's `index`-th generic argument, required to be a primitive integer type.
pub fn integer_param(
    input: &BuiltinFunctionInput<'_, '_, '_>,
    index: usize,
    name: &str,
) -> Result<IntegerType> {
    let type_ = type_param(input, index)?;
    type_
        .as_numeric()
        .and_then(|type_| type_.as_integer())
        .copied()
        .ok_or_else(|| {
            Error::new(
                ErrorId::InvalidMonomorphization,
                input.call_span,
                format!(
                    "invalid monomorphization of `{name}` intrinsic: \
                     expected basic integer type, found {}",
                    type_.description_for_error()
                ),
                "invalid generic argument",
                input.context.error_level,
            )
        })
}

/// The intrinsic's `index`-th generic argument, required to be a primitive float type.
pub fn float_param(
    input: &BuiltinFunctionInput<'_, '_, '_>,
    index: usize,
    name: &str,
) -> Result<FloatType> {
    let type_ = type_param(input, index)?;
    type_
        .as_numeric()
        .and_then(NumericType::as_float)
        .copied()
        .ok_or_else(|| {
            Error::new(
                ErrorId::InvalidMonomorphization,
                input.call_span,
                format!(
                    "invalid monomorphization of `{name}` intrinsic: \
                     expected basic float type, found {}",
                    type_.description_for_error()
                ),
                "invalid generic argument",
                input.context.error_level,
            )
        })
}

/// Write a two-field tuple or struct at the offsets its layout gives.
///
/// Written at the layout's offsets rather than end to end: the two agree only because
/// fields are packed without padding, and that rule lives in one place.
pub fn store_pair<A: MemoryStore, B: MemoryStore>(
    output: &MemoryRef,
    type_: &Type,
    first: &A,
    second: &B,
    context: Definitions<'_>,
) -> Result<MemoryRef> {
    let layout = type_.memory_layout(context)?;
    let fields = &layout
        .kind
        .as_struct_or_tuple()
        .context(ErrorLevel::Detailed, "expected a tuple return type")?
        .fields;
    ensure!(
        fields.len() == 2,
        ErrorLevel::Detailed,
        "expected a two-field tuple return type, found {} fields",
        fields.len()
    );
    // TODO: leave padding uninitialized
    output.fill(0)?;
    field_memory(output, &fields[0])?.store_value(first)?;
    field_memory(output, &fields[1])?.store_value(second)?;
    Ok(output.clone())
}

/// The part of `memory` that `field` occupies.
fn field_memory(memory: &MemoryRef, field: &FieldMemoryLayout) -> Result<MemoryRef> {
    let size = field
        .layout
        .size
        .context(ErrorLevel::Detailed, "unsized field")?;
    memory.slice(field.offset..field.offset + size)
}

/// Map `None` to an undefined behavior error.
pub trait OrUb<T>: Sized {
    /// If `self` is `None`, returns an undefined behavior error. Otherwise, returns `Ok` with the inner value.
    ///
    /// See [`ensure_or_ub`] for the condition-shaped counterpart.
    fn or_ub(self, what: impl Display) -> Result<T>;
}

impl<T> OrUb<T> for Option<T> {
    fn or_ub(self, what: impl Display) -> Result<T> {
        self.ok_or_else(|| undefined_behavior_spanless(what, ErrorLevel::Detailed))
    }
}

/// The bit count a shift intrinsic was given, or `None` if the operand is not one.
///
/// The amount arrives as its own integer type, so it is decoded here rather than by
/// dispatching a second time over all twelve. A negative or oversized value has no bit
/// count, and is already out of range for every type being shifted.
#[allow(
    clippy::useless_conversion,
    clippy::unnecessary_fallible_conversions,
    reason = "the conversion only cannot fail in the arms no wider than `u32`"
)]
pub fn shift_amount(memory: &MemoryRef, type_: IntegerType) -> Result<Option<u32>> {
    with_integer_type!(type_, |Amount| {
        Ok(u32::try_from(memory.load_value::<Amount>()?).ok())
    })
}

/// The memory holding `count` values of `pointee`, at the address the pointer holds.
///
/// Every intrinsic that takes a pointer and a count requires the whole range to sit inside
/// one allocation, so the two ways this can fail are both undefined behaviour in the
/// program rather than a fault in the interpreter: a byte count that overflows cannot
/// describe an allocation at all, and `Memory::load_ref` rejects an address in no live
/// buffer or a range running off the end of one.
pub fn pointed_memory(
    pointer: &MemoryRef,
    pointee: &Type,
    count: usize,
    name: &str,
    context: &ExecutionContext<'_, '_>,
) -> Result<MemoryRef> {
    let stride = pointee.byte_size(context.definitions)?;
    let size = count
        .checked_mul(stride)
        .or_ub(format_args!("the byte count of `{name}` overflowed"))?;
    let address = pointer.load_value::<usize>()?;
    // What `load_ref` would say adds nothing this message does not, and attaching it would
    // drag its backtrace into the diagnostic.
    context.memory().load_ref(address, size).map_err(|_| {
        undefined_behavior_spanless(
            format_args!(
                "`{name}` accessed {size} bytes at {address:#x}, \
                 which is not inside one allocation"
            ),
            ErrorLevel::Detailed,
        )
    })
}

/// Whether two pieces of memory overlap.
///
/// Addresses are real host addresses and two live buffers never overlap, so comparing the
/// address ranges answers exactly. An empty range overlaps nothing, whatever it points at.
pub fn overlaps(a: &MemoryRef, b: &MemoryRef) -> bool {
    a.len() != 0 && b.len() != 0 && a.addr() < b.addr() + b.len() && b.addr() < a.addr() + a.len()
}
