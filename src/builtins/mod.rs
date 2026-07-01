mod trait_definitions;

use {
    crate::{
        CORE_PACKAGE_ID,
        context::InterpreterContext,
        method::BuiltinFn,
        operators::WELL_KNOWN_TRAITS,
        package::Package,
        package_config::PackageConfig,
        package_id::LANGUAGE_PRELUDE_PACKAGE_ID,
        scope_path::{ScopePath, ScopePathComponent},
        trait_::{TraitImpl, TraitPath},
        type_::Type,
        value::{RefValue, TypeToConstRintrType, Value, ValueBox},
    },
    proc_macro2::Span,
    std::{
        ops::{BitAnd, BitOr, BitXor, Not},
        sync::Arc,
    },
    syn::Ident,
};

fn builtin_unary_fn<T1, T2, F>(f: F) -> BuiltinFn
where
    T1: Value,
    T2: Value,
    F: Fn(&T1) -> T2 + Send + Sync + 'static,
{
    Arc::new(move |args| {
        assert_eq!(args.len(), 2);
        let (span1, arg1) = &args[0];
        let arg1 = arg1.try_read(span1)?;
        let arg1 = arg1.downcast_ref::<T1>().expect("value type mismatch");
        Ok(ValueBox::new(f(arg1)))
    })
}

fn builtin_binary_fn<T1, T2, T3, F>(f: F) -> BuiltinFn
where
    T1: Value,
    T2: Value,
    T3: Value,
    F: Fn(&T1, &T2) -> T3 + Send + Sync + 'static,
{
    Arc::new(move |args| {
        assert_eq!(args.len(), 2);
        let (span1, arg1) = &args[0];
        let (span2, arg2) = &args[1];
        let arg1 = arg1.try_read(span1)?;
        let arg1 = arg1.downcast_ref::<T1>().expect("value type mismatch");
        let arg2 = arg2.try_read(span2)?;
        let arg2 = arg2.downcast_ref::<T2>().expect("value type mismatch");
        Ok(ValueBox::new(f(arg1, arg2)))
    })
}

fn builtin_binary_ref_fn<T1, T2, T3, F>(f: F) -> BuiltinFn
where
    T1: Value,
    T2: Value,
    T3: Value,
    F: Fn(&T1, &T2) -> T3 + Send + Sync + 'static,
{
    Arc::new(move |args| {
        assert_eq!(args.len(), 2);
        let (span1, arg1) = &args[0];
        let (span2, arg2) = &args[1];
        let arg1 = arg1.try_read(span1)?;
        let arg1 = arg1
            .downcast_ref::<RefValue>()
            .expect("value type mismatch");
        let arg1_target = arg1.target(span1)?;
        let arg1_target = arg1_target
            .downcast_ref::<T1>()
            .expect("value type mismatch");
        let arg2 = arg2.try_read(span1)?;
        let arg2 = arg2
            .downcast_ref::<RefValue>()
            .expect("value type mismatch");
        let arg2_target = arg2.target(span2)?;
        let arg2_target = arg2_target
            .downcast_ref::<T2>()
            .expect("value type mismatch");
        Ok(ValueBox::new(f(arg1_target, arg2_target)))
    })
}

fn override_unary_fn<T1, T2, F>(
    context: &InterpreterContext,
    impl_: &TraitImpl,
    method_name: &str,
    f: F,
) -> anyhow::Result<()>
where
    T1: Value,
    T2: Value,
    F: Fn(&T1) -> T2 + Send + Sync + 'static,
{
    let mut impl_ = impl_.resolved_mut(context)?;
    impl_.method_mut(method_name)?.builtin = Some(builtin_unary_fn(f));
    Ok(())
}

fn override_clone_impl<T1>(context: &InterpreterContext, impl_: &TraitImpl) -> anyhow::Result<bool>
where
    T1: Value + Clone,
{
    if impl_.trait_path() == &WELL_KNOWN_TRAITS.clone {
        override_unary_fn(context, impl_, "clone", |value: &T1| value.clone())?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn override_partialeq_impl<T1>(
    context: &InterpreterContext,
    impl_: &TraitImpl,
) -> anyhow::Result<bool>
where
    T1: Value + PartialEq,
{
    if impl_.trait_path() == &WELL_KNOWN_TRAITS.partial_eq {
        override_binary_ref_fn(context, impl_, "eq", |a: &T1, b: &T1| a.eq(b))?;
        override_binary_ref_fn(context, impl_, "ne", |a: &T1, b: &T1| a.ne(b))?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn override_partialord_impl<T1>(
    context: &InterpreterContext,
    impl_: &TraitImpl,
) -> anyhow::Result<bool>
where
    T1: Value + PartialOrd,
{
    if impl_.trait_path() == &WELL_KNOWN_TRAITS.partial_ord {
        override_binary_ref_fn(context, impl_, "lt", |a: &T1, b: &T1| a.lt(b))?;
        override_binary_ref_fn(context, impl_, "le", |a: &T1, b: &T1| a.le(b))?;
        override_binary_ref_fn(context, impl_, "gt", |a: &T1, b: &T1| a.gt(b))?;
        override_binary_ref_fn(context, impl_, "ge", |a: &T1, b: &T1| a.ge(b))?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn override_bitand_impl<T1>(context: &InterpreterContext, impl_: &TraitImpl) -> anyhow::Result<bool>
where
    T1: Value + BitAnd + Copy,
    <T1 as BitAnd>::Output: Value,
{
    override_binary_impl(
        context,
        impl_,
        &WELL_KNOWN_TRAITS.bit_and,
        "bitand",
        |a: &T1, b: &T1| a.bitand(*b),
    )
}

fn override_bitor_impl<T1>(context: &InterpreterContext, impl_: &TraitImpl) -> anyhow::Result<bool>
where
    T1: Value + BitOr + Copy,
    <T1 as BitOr>::Output: Value,
{
    override_binary_impl(
        context,
        impl_,
        &WELL_KNOWN_TRAITS.bit_or,
        "bitor",
        |a: &T1, b: &T1| a.bitor(*b),
    )
}

fn override_bitxor_impl<T1>(context: &InterpreterContext, impl_: &TraitImpl) -> anyhow::Result<bool>
where
    T1: Value + BitXor + Copy,
    <T1 as BitXor>::Output: Value,
{
    override_binary_impl(
        context,
        impl_,
        &WELL_KNOWN_TRAITS.bit_xor,
        "bitxor",
        |a: &T1, b: &T1| a.bitxor(*b),
    )
}

fn override_not_impl<T1>(context: &InterpreterContext, impl_: &TraitImpl) -> anyhow::Result<bool>
where
    T1: Value + Not + Copy,
    <T1 as Not>::Output: Value,
{
    if impl_.trait_path() == &WELL_KNOWN_TRAITS.not {
        override_unary_fn(context, impl_, "not", |a: &T1| a.not())?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn override_binary_fn<T1, T2, T3, F>(
    context: &InterpreterContext,
    impl_: &TraitImpl,
    method_name: &str,
    f: F,
) -> anyhow::Result<()>
where
    T1: Value,
    T2: Value,
    T3: Value,
    F: Fn(&T1, &T2) -> T3 + Send + Sync + 'static,
{
    let mut impl_ = impl_.resolved_mut(context)?;
    impl_.method_mut(method_name)?.builtin = Some(builtin_binary_fn(f));
    Ok(())
}

fn override_unary_impl<T1, T2, F>(
    context: &InterpreterContext,
    impl_: &TraitImpl,
    trait_path: &TraitPath,
    method_name: &str,
    f: F,
) -> anyhow::Result<bool>
where
    T1: Value,
    T2: Value,
    F: Fn(&T1) -> T2 + Send + Sync + 'static,
{
    if impl_.trait_path() == trait_path {
        override_unary_fn(context, impl_, method_name, f)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn override_binary_impl<T1, T2, T3, F>(
    context: &InterpreterContext,
    impl_: &TraitImpl,
    trait_path: &TraitPath,
    method_name: &str,
    f: F,
) -> anyhow::Result<bool>
where
    T1: Value,
    T2: Value,
    T3: Value,
    F: Fn(&T1, &T2) -> T3 + Send + Sync + 'static,
{
    if impl_.trait_path() == trait_path {
        override_binary_fn(context, impl_, method_name, f)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn override_binary_ref_fn<T1, T2, T3, F>(
    context: &InterpreterContext,
    impl_: &TraitImpl,
    method_name: &str,
    f: F,
) -> anyhow::Result<()>
where
    T1: Value,
    T2: Value,
    T3: Value,
    F: Fn(&T1, &T2) -> T3 + Send + Sync + 'static,
{
    let mut impl_ = impl_.resolved_mut(context)?;
    impl_.method_mut(method_name)?.builtin = Some(builtin_binary_ref_fn(f));
    Ok(())
}

pub fn override_integer_builtins<T>(
    context: &InterpreterContext,
    overflow_checks: bool,
    checked_add: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
    wrapping_add: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    checked_sub: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
    wrapping_sub: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    checked_mul: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
    wrapping_mul: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    checked_div: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
    wrapping_div: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    checked_rem: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
    wrapping_rem: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    checked_shl: impl Fn(T, u32) -> Option<T> + Copy + Send + Sync + 'static,
    wrapping_shl: impl Fn(T, u32) -> T + Copy + Send + Sync + 'static,
    checked_shr: impl Fn(T, u32) -> Option<T> + Copy + Send + Sync + 'static,
    wrapping_shr: impl Fn(T, u32) -> T + Copy + Send + Sync + 'static,
    extra: impl Fn(&InterpreterContext, bool, &TraitImpl) -> anyhow::Result<bool>,
) -> anyhow::Result<()>
where
    T: TypeToConstRintrType + Value + Copy + PartialEq + PartialOrd + BitAnd + BitOr + BitXor + Not,
    <T as BitAnd>::Output: Value,
    <T as BitOr>::Output: Value,
    <T as BitXor>::Output: Value,
    <T as Not>::Output: Value,
{
    let type_ = T::RINTR_TYPE;
    let traits = &WELL_KNOWN_TRAITS;
    let int_impls = context.scopes.trait_impls(&CORE_PACKAGE_ID, &type_)?;
    for impl_ in int_impls {
        let handled = override_clone_impl::<T>(context, impl_)?
            || override_partialeq_impl::<T>(context, impl_)?
            || override_partialord_impl::<T>(context, impl_)?
            || override_bitand_impl::<T>(context, impl_)?
            || override_bitor_impl::<T>(context, impl_)?
            || override_bitxor_impl::<T>(context, impl_)?
            || override_not_impl::<T>(context, impl_)?;
        if handled {
            continue;
        }
        let handled = if overflow_checks {
            override_binary_impl(context, impl_, &traits.add, "add", move |a: &T, b: &T| {
                checked_add(*a, *b).expect("attempt to add with overflow")
            })? || override_binary_impl(context, impl_, &traits.sub, "sub", move |a: &T, b: &T| {
                checked_sub(*a, *b).expect("attempt to subtract with overflow")
            })? || override_binary_impl(context, impl_, &traits.mul, "mul", move |a: &T, b: &T| {
                checked_mul(*a, *b).expect("attempt to multiply with overflow")
            })? || override_binary_impl(context, impl_, &traits.div, "div", move |a: &T, b: &T| {
                checked_div(*a, *b).expect("attempt to divide by zero or with overflow")
            })? || override_binary_impl(context, impl_, &traits.rem, "rem", move |a: &T, b: &T| {
                checked_rem(*a, *b)
                    .expect("attempt to calculate the remainder with a divisor of zero")
            })? || override_binary_impl(
                context,
                impl_,
                &traits.shl,
                "shl",
                move |a: &T, b: &u32| {
                    checked_shl(*a, *b).expect("attempt to shift left with overflow")
                },
            )? || override_binary_impl(
                context,
                impl_,
                &traits.shr,
                "shr",
                move |a: &T, b: &u32| {
                    checked_shr(*a, *b).expect("attempt to shift right with overflow")
                },
            )?
        } else {
            override_binary_impl(context, impl_, &traits.add, "add", move |a: &T, b: &T| {
                wrapping_add(*a, *b)
            })? || override_binary_impl(context, impl_, &traits.sub, "sub", move |a: &T, b: &T| {
                wrapping_sub(*a, *b)
            })? || override_binary_impl(context, impl_, &traits.mul, "mul", move |a: &T, b: &T| {
                wrapping_mul(*a, *b)
            })? || override_binary_impl(context, impl_, &traits.div, "div", move |a: &T, b: &T| {
                wrapping_div(*a, *b)
            })? || override_binary_impl(context, impl_, &traits.rem, "rem", move |a: &T, b: &T| {
                wrapping_rem(*a, *b)
            })? || override_binary_impl(
                context,
                impl_,
                &traits.shl,
                "shl",
                move |a: &T, b: &u32| wrapping_shl(*a, *b),
            )? || override_binary_impl(
                context,
                impl_,
                &traits.shr,
                "shr",
                move |a: &T, b: &u32| wrapping_shr(*a, *b),
            )?
        };
        if handled {
            continue;
        }
        extra(context, overflow_checks, impl_)?;
    }
    Ok(())
}

pub fn override_signed_integer_builtins<T>(
    context: &InterpreterContext,
    overflow_checks: bool,
    impl_: &TraitImpl,
    checked_neg: impl Fn(T) -> Option<T> + Copy + Send + Sync + 'static,
    wrapping_neg: impl Fn(T) -> T + Copy + Send + Sync + 'static,
) -> anyhow::Result<bool>
where
    T: TypeToConstRintrType + Value + Copy,
{
    let traits = &WELL_KNOWN_TRAITS;
    if overflow_checks {
        override_unary_impl(context, impl_, &traits.neg, "neg", move |a: &T| {
            checked_neg(*a).expect("attempt to negate with overflow")
        })
    } else {
        override_unary_impl(context, impl_, &traits.neg, "neg", move |a: &T| {
            wrapping_neg(*a)
        })
    }
}

pub fn override_builtins(
    context: &mut InterpreterContext,
    overflow_checks: bool,
) -> anyhow::Result<()> {
    let traits = &WELL_KNOWN_TRAITS;

    let bool_impls = context.scopes.trait_impls(&CORE_PACKAGE_ID, &Type::Bool)?;
    for impl_ in bool_impls {
        override_clone_impl::<bool>(context, impl_)?
            || override_partialeq_impl::<bool>(context, impl_)?
            || override_partialord_impl::<bool>(context, impl_)?
            || override_bitand_impl::<bool>(context, impl_)?
            || override_bitor_impl::<bool>(context, impl_)?
            || override_bitxor_impl::<bool>(context, impl_)?
            || override_not_impl::<bool>(context, impl_)?;
    }

    macro_rules! override_integer_builtins {
        ($ty:ty, $extra: expr) => {
            override_integer_builtins::<$ty>(
                context,
                overflow_checks,
                <$ty>::checked_add,
                <$ty>::wrapping_add,
                <$ty>::checked_sub,
                <$ty>::wrapping_sub,
                <$ty>::checked_mul,
                <$ty>::wrapping_mul,
                <$ty>::checked_div,
                <$ty>::wrapping_div,
                <$ty>::checked_rem,
                <$ty>::wrapping_rem,
                <$ty>::checked_shl,
                <$ty>::wrapping_shl,
                <$ty>::checked_shr,
                <$ty>::wrapping_shr,
                $extra,
            )
        };
    }

    macro_rules! override_signed_integer_builtins {
        ($ty:ty) => {
            override_integer_builtins!($ty, |context, overflow_checks, impl_| {
                override_signed_integer_builtins::<$ty>(
                    context,
                    overflow_checks,
                    impl_,
                    <$ty>::checked_neg,
                    <$ty>::wrapping_neg,
                )
            })?;
        };
    }

    macro_rules! override_unsigned_integer_builtins {
        ($ty:ty) => {
            override_integer_builtins!($ty, |_context, _overflow_checks, _impl_| Ok(false))?;
        };
    }

    override_signed_integer_builtins!(i8);
    override_signed_integer_builtins!(i16);
    override_signed_integer_builtins!(i32);
    override_signed_integer_builtins!(i64);
    override_signed_integer_builtins!(i128);
    override_signed_integer_builtins!(isize);
    override_unsigned_integer_builtins!(u8);
    override_unsigned_integer_builtins!(u16);
    override_unsigned_integer_builtins!(u32);
    override_unsigned_integer_builtins!(u64);
    override_unsigned_integer_builtins!(u128);
    override_unsigned_integer_builtins!(usize);

    let f32_impls = context.scopes.all_trait_impls(&Type::F32);
    for impl_ in f32_impls {
        if impl_.trait_path() == &traits.div {
            let mut impl_ = impl_.resolved_mut(context)?;
            impl_.method_mut("div")?.builtin = Some(builtin_binary_fn(|a: &f32, b: &f32| *a / *b));
        }
    }

    Ok(())
}

pub fn register_language_prelude(context: &mut InterpreterContext) -> anyhow::Result<()> {
    let package = Package::new(
        PackageConfig {
            package_id: LANGUAGE_PRELUDE_PACKAGE_ID.clone(),
            crate_name: Ident::new("_", Span::call_site()),
            overflow_checks: context.overflow_checks,
            test: false,
            dependencies: Default::default(),
        },
        None,
    )?;
    context.scopes.add_package(package)?;
    let scope_path = ScopePath::new_package_root(LANGUAGE_PRELUDE_PACKAGE_ID.clone());
    let span = Span::call_site();
    for name in [
        "bool", "char", "i8", "i16", "i32", "i64", "i128", "u8", "u16", "u32", "u64", "u128",
        "isize", "usize", "f32", "f64", "f128", "f16",
    ] {
        context.scopes.add_scope(
            &scope_path,
            ScopePathComponent::Type(Ident::new(name, span.clone())),
            &span,
        )?;
    }

    Ok(())
}
