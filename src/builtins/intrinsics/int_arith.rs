//! Integer arithmetic intrinsics.
//!
//! The `unchecked_*` family is undefined behaviour on overflow rather than wrapping, so
//! each one is the matching `checked_*` operation plus [`OrUb::or_ub`]: that `Option` is
//! already the answer to "did this stay in range?".

use {
    crate::{
        Context, Error, ErrorLevel, Result,
        builtins::{
            BuiltinFunctionInput,
            intrinsics::dispatch::{
                OrUb, ensure_or_ub, integer_param, override_int_binary, override_int_binary_pair,
                override_int_shift, type_param, with_integer_type,
            },
            override_fn,
        },
        context::InterpreterContext,
        ensure,
        execution::MemoryRef,
        layout::MemoryLayout,
        type_::{EnumType, IntegerType, Type},
        well_known::WELL_KNOWN,
    },
    std::cmp::Ordering,
};

pub fn override_int_arith_intrinsics(context: &mut InterpreterContext) -> Result<()> {
    override_int_binary!(context, wrapping_add, |a, b: T| Ok(a.wrapping_add(b)));
    override_int_binary!(context, wrapping_sub, |a, b: T| Ok(a.wrapping_sub(b)));
    override_int_binary!(context, wrapping_mul, |a, b: T| Ok(a.wrapping_mul(b)));

    override_int_binary!(context, saturating_add, |a, b: T| Ok(a.saturating_add(b)));
    override_int_binary!(context, saturating_sub, |a, b: T| Ok(a.saturating_sub(b)));

    override_int_binary!(context, unchecked_add, |a, b: T| a
        .checked_add(b)
        .or_ub("overflow in `unchecked_add`"));
    override_int_binary!(context, unchecked_sub, |a, b: T| a
        .checked_sub(b)
        .or_ub("overflow in `unchecked_sub`"));
    override_int_binary!(context, unchecked_mul, |a, b: T| a
        .checked_mul(b)
        .or_ub("overflow in `unchecked_mul`"));
    // `checked_div` and `checked_rem` are `None` both for a zero divisor and for the one
    // overflowing division, `MIN / -1`. Both are undefined behaviour here.
    override_int_binary!(context, unchecked_div, |a, b: T| a
        .checked_div(b)
        .or_ub("division by zero or overflow in `unchecked_div`"));
    override_int_binary!(context, unchecked_rem, |a, b: T| a
        .checked_rem(b)
        .or_ub("division by zero or overflow in `unchecked_rem`"));
    override_int_shift!(context, unchecked_shl, |a, shift: T| {
        let shift = shift
            .filter(|shift| *shift < T::BITS)
            .or_ub("shift amount out of range in `unchecked_shl`")?;
        Ok(a.wrapping_shl(shift))
    });
    override_int_shift!(context, unchecked_shr, |a, shift: T| {
        let shift = shift
            .filter(|shift| *shift < T::BITS)
            .or_ub("shift amount out of range in `unchecked_shr`")?;
        Ok(a.wrapping_shr(shift))
    });

    // `exact_div` promises the division is exact, so a remainder is undefined behaviour
    // on top of what `unchecked_div` already rules out.
    override_int_binary!(context, exact_div, |a, b: T| {
        let quotient = a
            .checked_div(b)
            .or_ub("division by zero or overflow in `exact_div`")?;
        ensure_or_ub!(
            a.wrapping_rem(b) == 0,
            "inexact division in `exact_div`: {a} is not a multiple of {b}"
        );
        Ok(quotient)
    });

    override_int_binary_pair!(context, add_with_overflow, |a, b: T| Ok(
        a.overflowing_add(b)
    ));
    override_int_binary_pair!(context, sub_with_overflow, |a, b: T| Ok(
        a.overflowing_sub(b)
    ));
    override_int_binary_pair!(context, mul_with_overflow, |a, b: T| Ok(
        a.overflowing_mul(b)
    ));

    let ordering_bytes = OrderingBytes::new(context)?;
    override_fn(
        context,
        "core::intrinsics::three_way_compare",
        move |input| three_way_compare(input, &ordering_bytes),
    )?;
    Ok(())
}

/// The byte image of each `core::cmp::Ordering` value, built once at registration.
///
/// `three_way_compare` is `Ord::cmp` for the primitive integers, so it runs inside every
/// comparison and sort `core` performs. The three values are laid out up front so that
/// the intrinsic can copy them.
struct OrderingBytes {
    less: Vec<u8>,
    equal: Vec<u8>,
    greater: Vec<u8>,
}

impl OrderingBytes {
    fn new(context: &InterpreterContext) -> Result<Self> {
        let ordering = Type::Enum(EnumType::new(WELL_KNOWN.types.ordering.clone(), Vec::new()));
        let layout = ordering.memory_layout(context.definitions())?;
        Ok(Self {
            less: unit_variant_bytes(&ordering, &layout, "Less")?,
            equal: unit_variant_bytes(&ordering, &layout, "Equal")?,
            greater: unit_variant_bytes(&ordering, &layout, "Greater")?,
        })
    }

    fn get(&self, ordering: Ordering) -> &[u8] {
        match ordering {
            Ordering::Less => &self.less,
            Ordering::Equal => &self.equal,
            Ordering::Greater => &self.greater,
        }
    }
}

/// The whole byte image of a unit variant: with no fields to fill, the discriminant is all
/// there is to the value.
///
/// Read out of the layout rather than named here: `Ordering` is `#[repr(i8)]` with
/// `Less = -1`, and which bytes that is is the layout's business.
fn unit_variant_bytes(type_: &Type, layout: &MemoryLayout, variant: &str) -> Result<Vec<u8>> {
    let size = layout
        .size
        .with_context(ErrorLevel::Detailed, || format!("`{type_}` is unsized"))?;
    let enum_layout = layout
        .kind
        .as_enum()
        .with_context(ErrorLevel::Detailed, || format!("`{type_}` is not an enum"))?;
    let found = enum_layout
        .variants
        .iter()
        .find(|candidate| *candidate.variant.ident() == variant)
        .with_context(ErrorLevel::Detailed, || {
            format!("`{type_}` has no variant `{variant}`")
        })?;
    let discriminant = enum_layout
        .discriminant_byte_range
        .clone()
        .with_context(ErrorLevel::Detailed, || {
            format!("`{type_}` has no discriminant")
        })?;
    ensure!(
        discriminant.len() == found.discriminant.len(),
        ErrorLevel::Detailed,
        "`{type_}::{variant}` has a {}-byte discriminant in a {}-byte slot",
        found.discriminant.len(),
        discriminant.len()
    );
    let mut bytes = vec![0; size];
    bytes[discriminant].copy_from_slice(&found.discriminant);
    Ok(bytes)
}

/// The integer type `three_way_compare` compares at.
///
/// `ord_impl!` writes `Ord` for `char` as well as for the integers, so the intrinsic has to
/// accept it. A `char` is ordered by code point, which is `u32` order over the same four
/// bytes, so it compares as a `u32` rather than earning an arm of its own.
fn three_way_compare_type(input: &BuiltinFunctionInput<'_, '_, '_>) -> Result<IntegerType> {
    if type_param(input, 0)? == &Type::CHAR {
        return Ok(IntegerType::U32);
    }
    integer_param(input, 0, "three_way_compare")
}

/// `three_way_compare(lhs, rhs)`: `Ord::cmp` for the primitive integers and `char`, in one
/// step.
fn three_way_compare(
    input: BuiltinFunctionInput<'_, '_, '_>,
    ordering_bytes: &OrderingBytes,
) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 2)?;
    let type_ = three_way_compare_type(&input)?;
    let ordering = with_integer_type!(type_, |T| {
        let lhs = input.arguments[0].value.load_value::<T>()?;
        let rhs = input.arguments[1].value.load_value::<T>()?;
        Ok::<_, Error>(lhs.cmp(&rhs))
    })?;
    input
        .output_memory
        .set_from_slice(ordering_bytes.get(ordering))?;
    Ok(input.output_memory.clone())
}
