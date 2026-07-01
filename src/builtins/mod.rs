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
        trait_::TraitPath,
        type_::Type,
        value::{RefValue, TypeToConstRintrType, Value, ValueBox},
    },
    anyhow::bail,
    itertools::Itertools,
    proc_macro2::Span,
    std::{
        collections::HashMap,
        ops::{BitAnd, BitOr, BitXor, Div, Not},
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
        assert_eq!(args.len(), 1);
        let (span1, arg1) = &args[0];
        let arg1 = arg1.try_read(span1)?;
        let arg1 = arg1.downcast_ref::<T1>().expect("value type mismatch");
        Ok(ValueBox::new(f(arg1)))
    })
}

fn builtin_unary_ref_fn<T1, T2, F>(f: F) -> BuiltinFn
where
    T1: Value,
    T2: Value,
    F: Fn(&T1) -> T2 + Send + Sync + 'static,
{
    Arc::new(move |args| {
        assert_eq!(args.len(), 1);
        let (span1, arg1) = &args[0];
        let arg1 = arg1.try_read(span1)?;
        let arg1 = arg1
            .downcast_ref::<RefValue>()
            .expect("value type mismatch");
        let arg1_target = arg1.target(span1)?;
        let arg1_target = arg1_target
            .downcast_ref::<T1>()
            .expect("value type mismatch");
        Ok(ValueBox::new(f(arg1_target)))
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

struct TraitImplOverride {
    trait_path: TraitPath,
    self_type: Type,
    methods: Vec<(&'static str, BuiltinFn)>,
}

impl TraitImplOverride {
    fn new(
        trait_path: &TraitPath,
        self_type: Type,
        method_name: &'static str,
        f: BuiltinFn,
    ) -> Self {
        Self {
            trait_path: trait_path.clone(),
            self_type,
            methods: vec![(method_name, f)],
        }
    }

    fn multi_method(
        trait_path: &TraitPath,
        self_type: Type,
        methods: Vec<(&'static str, BuiltinFn)>,
    ) -> Self {
        Self {
            trait_path: trait_path.clone(),
            self_type,
            methods,
        }
    }

    fn unary<T1, T2, F>(trait_path: &TraitPath, method_name: &'static str, f: F) -> Self
    where
        T1: Value + TypeToConstRintrType,
        T2: Value,
        F: Fn(&T1) -> T2 + Send + Sync + 'static,
    {
        Self::new(trait_path, T1::RINTR_TYPE, method_name, builtin_unary_fn(f))
    }

    fn unary_ref<T1, T2, F>(trait_path: &TraitPath, method_name: &'static str, f: F) -> Self
    where
        T1: Value + TypeToConstRintrType,
        T2: Value,
        F: Fn(&T1) -> T2 + Send + Sync + 'static,
    {
        Self::new(
            trait_path,
            T1::RINTR_TYPE,
            method_name,
            builtin_unary_ref_fn(f),
        )
    }

    fn binary<T1, T2, T3, F>(trait_path: &TraitPath, method_name: &'static str, f: F) -> Self
    where
        T1: Value + TypeToConstRintrType,
        T2: Value,
        T3: Value,
        F: Fn(&T1, &T2) -> T3 + Send + Sync + 'static,
    {
        Self::new(
            trait_path,
            T1::RINTR_TYPE,
            method_name,
            builtin_binary_fn(f),
        )
    }

    #[expect(dead_code)]
    fn binary_ref<T1, T2, T3, F>(trait_path: &TraitPath, method_name: &'static str, f: F) -> Self
    where
        T1: Value + TypeToConstRintrType,
        T2: Value,
        T3: Value,
        F: Fn(&T1, &T2) -> T3 + Send + Sync + 'static,
    {
        Self::new(
            trait_path,
            T1::RINTR_TYPE,
            method_name,
            builtin_binary_ref_fn(f),
        )
    }

    fn clone<T: Value + TypeToConstRintrType + Clone>() -> Self {
        Self::unary_ref(&WELL_KNOWN_TRAITS.clone, "clone", |v: &T| v.clone())
    }

    fn partial_eq<T: Value + TypeToConstRintrType + PartialEq>() -> Self {
        Self::multi_method(
            &WELL_KNOWN_TRAITS.partial_eq,
            T::RINTR_TYPE,
            vec![
                ("eq", builtin_binary_ref_fn(|a: &T, b: &T| a.eq(b))),
                ("ne", builtin_binary_ref_fn(|a: &T, b: &T| a.ne(b))),
            ],
        )
    }

    fn partial_ord<T: Value + TypeToConstRintrType + PartialOrd>() -> Self {
        Self::multi_method(
            &WELL_KNOWN_TRAITS.partial_ord,
            T::RINTR_TYPE,
            vec![
                ("lt", builtin_binary_ref_fn(|a: &T, b: &T| a.lt(b))),
                ("le", builtin_binary_ref_fn(|a: &T, b: &T| a.le(b))),
                ("gt", builtin_binary_ref_fn(|a: &T, b: &T| a.gt(b))),
                ("ge", builtin_binary_ref_fn(|a: &T, b: &T| a.ge(b))),
            ],
        )
    }

    fn bit_and<T>() -> Self
    where
        T: Value + TypeToConstRintrType + BitAnd + Copy,
        <T as BitAnd>::Output: Value,
    {
        Self::binary(&WELL_KNOWN_TRAITS.bit_and, "bitand", |a: &T, b: &T| {
            a.bitand(*b)
        })
    }

    fn bit_or<T>() -> Self
    where
        T: Value + TypeToConstRintrType + BitOr + Copy,
        <T as BitOr>::Output: Value,
    {
        Self::binary(&WELL_KNOWN_TRAITS.bit_or, "bitor", |a: &T, b: &T| {
            a.bitor(*b)
        })
    }

    fn bit_xor<T>() -> Self
    where
        T: Value + TypeToConstRintrType + BitXor + Copy,
        <T as BitXor>::Output: Value,
    {
        Self::binary(&WELL_KNOWN_TRAITS.bit_xor, "bitxor", |a: &T, b: &T| {
            a.bitxor(*b)
        })
    }

    fn not<T>() -> Self
    where
        T: Value + TypeToConstRintrType + Not + Copy,
        <T as Not>::Output: Value,
    {
        Self::unary(&WELL_KNOWN_TRAITS.not, "not", |a: &T| a.not())
    }

    fn div<T>() -> Self
    where
        T: Value + TypeToConstRintrType + Div + Copy,
        <T as Div>::Output: Value,
    {
        Self::binary(&WELL_KNOWN_TRAITS.div, "div", |a: &T, b: &T| a.div(*b))
    }

    fn add_alt<T>(
        overflow_checks: bool,
        checked: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.add;
        let method = "add";
        if overflow_checks {
            Self::binary(trait_, method, move |a: &T, b: &T| {
                checked(*a, *b).expect("attempt to add with overflow")
            })
        } else {
            Self::binary(trait_, method, move |a: &T, b: &T| wrapping(*a, *b))
        }
    }

    fn sub_alt<T>(
        overflow_checks: bool,
        checked: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.sub;
        let method = "sub";
        if overflow_checks {
            Self::binary(trait_, method, move |a: &T, b: &T| {
                checked(*a, *b).expect("attempt to subtract with overflow")
            })
        } else {
            Self::binary(trait_, method, move |a: &T, b: &T| wrapping(*a, *b))
        }
    }

    fn mul_alt<T>(
        overflow_checks: bool,
        checked: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.mul;
        let method = "mul";
        if overflow_checks {
            Self::binary(trait_, method, move |a: &T, b: &T| {
                checked(*a, *b).expect("attempt to multiply with overflow")
            })
        } else {
            Self::binary(trait_, method, move |a: &T, b: &T| wrapping(*a, *b))
        }
    }

    fn div_alt<T>(
        overflow_checks: bool,
        checked: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.div;
        let method = "div";
        if overflow_checks {
            Self::binary(trait_, method, move |a: &T, b: &T| {
                checked(*a, *b).expect("attempt to divide by zero or with overflow")
            })
        } else {
            Self::binary(trait_, method, move |a: &T, b: &T| wrapping(*a, *b))
        }
    }

    fn rem_alt<T>(
        overflow_checks: bool,
        checked: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.rem;
        let method = "rem";
        if overflow_checks {
            Self::binary(trait_, method, move |a: &T, b: &T| {
                checked(*a, *b).expect("attempt to calculate the remainder with a divisor of zero")
            })
        } else {
            Self::binary(trait_, method, move |a: &T, b: &T| wrapping(*a, *b))
        }
    }

    #[expect(dead_code)]
    fn shl_alt<T>(
        overflow_checks: bool,
        checked: impl Fn(T, u32) -> Option<T> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T, u32) -> T + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.shl;
        let method = "shl";
        if overflow_checks {
            Self::binary(trait_, method, move |a: &T, b: &u32| {
                checked(*a, *b).expect("attempt to shift left with overflow")
            })
        } else {
            Self::binary(trait_, method, move |a: &T, b: &u32| wrapping(*a, *b))
        }
    }

    #[expect(dead_code)]
    fn shr_alt<T>(
        overflow_checks: bool,
        checked: impl Fn(T, u32) -> Option<T> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T, u32) -> T + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.shr;
        let method = "shr";
        if overflow_checks {
            Self::binary(trait_, method, move |a: &T, b: &u32| {
                checked(*a, *b).expect("attempt to shift right with overflow")
            })
        } else {
            Self::binary(trait_, method, move |a: &T, b: &u32| wrapping(*a, *b))
        }
    }

    fn neg_alt<T>(
        overflow_checks: bool,
        checked: impl Fn(T) -> Option<T> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T) -> T + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.neg;
        let method = "neg";
        if overflow_checks {
            Self::unary(trait_, method, move |a: &T| {
                checked(*a).expect("attempt to negate with overflow")
            })
        } else {
            Self::unary(trait_, method, move |a: &T| wrapping(*a))
        }
    }
}

pub fn override_builtins(
    context: &mut InterpreterContext,
    overflow_checks: bool,
) -> anyhow::Result<()> {
    macro_rules! integer_builtins {
        ($ty:ty) => {
            [
                TraitImplOverride::clone::<$ty>(),
                TraitImplOverride::partial_eq::<$ty>(),
                TraitImplOverride::partial_ord::<$ty>(),
                TraitImplOverride::bit_and::<$ty>(),
                TraitImplOverride::bit_or::<$ty>(),
                TraitImplOverride::bit_xor::<$ty>(),
                TraitImplOverride::not::<$ty>(),
                TraitImplOverride::add_alt(
                    overflow_checks,
                    <$ty>::checked_add,
                    <$ty>::wrapping_add,
                ),
                TraitImplOverride::sub_alt(
                    overflow_checks,
                    <$ty>::checked_sub,
                    <$ty>::wrapping_sub,
                ),
                TraitImplOverride::mul_alt(
                    overflow_checks,
                    <$ty>::checked_mul,
                    <$ty>::wrapping_mul,
                ),
                TraitImplOverride::div_alt(
                    overflow_checks,
                    <$ty>::checked_div,
                    <$ty>::wrapping_div,
                ),
                TraitImplOverride::rem_alt(
                    overflow_checks,
                    <$ty>::checked_rem,
                    <$ty>::wrapping_rem,
                ),
                // TODO: re-enable after supporting generic traits
                // TraitImplOverride::shl_alt(
                //     overflow_checks,
                //     <$ty>::checked_shl,
                //     <$ty>::wrapping_shl,
                // ),
                // TraitImplOverride::shr_alt(
                //     overflow_checks,
                //     <$ty>::checked_shr,
                //     <$ty>::wrapping_shr,
                // ),
            ]
            .into_iter()
        };
    }

    macro_rules! signed_integer_builtins {
        ($ty:ty) => {
            integer_builtins!($ty).chain([TraitImplOverride::neg_alt(
                overflow_checks,
                <$ty>::checked_neg,
                <$ty>::wrapping_neg,
            )])
        };
    }

    let overrides = [
        TraitImplOverride::clone::<bool>(),
        TraitImplOverride::partial_eq::<bool>(),
        TraitImplOverride::partial_ord::<bool>(),
        TraitImplOverride::bit_and::<bool>(),
        TraitImplOverride::bit_or::<bool>(),
        TraitImplOverride::bit_xor::<bool>(),
        TraitImplOverride::not::<bool>(),
        TraitImplOverride::div::<f32>(),
    ]
    .into_iter()
    .chain(signed_integer_builtins!(i8))
    .chain(signed_integer_builtins!(i16))
    .chain(signed_integer_builtins!(i32))
    .chain(signed_integer_builtins!(i64))
    .chain(signed_integer_builtins!(i128))
    .chain(signed_integer_builtins!(isize))
    .chain(integer_builtins!(u8))
    .chain(integer_builtins!(u16))
    .chain(integer_builtins!(u32))
    .chain(integer_builtins!(u64))
    .chain(integer_builtins!(u128))
    .chain(integer_builtins!(usize));

    let mut overrides_map = HashMap::<Type, HashMap<TraitPath, TraitImplOverride>>::new();
    for override_ in overrides {
        let old = overrides_map
            .entry(override_.self_type.clone())
            .or_default()
            .insert(override_.trait_path.clone(), override_);
        if let Some(old) = old {
            bail!(
                "duplicate override: {} for {}",
                old.trait_path.ident,
                old.self_type
            );
        }
    }

    #[allow(clippy::iter_over_hash_type, reason = "order doesn't matter")]
    for (self_type, mut overrides) in overrides_map {
        let impls = context.scopes.trait_impls(&CORE_PACKAGE_ID, &self_type)?;
        for impl_ in impls {
            if let Some(override_) = overrides.remove(impl_.trait_path()) {
                let mut resolved = impl_.resolved_mut(context)?;
                for (name, f) in override_.methods {
                    resolved.method_mut(name)?.builtin = Some(f);
                }
            }
        }
        if !overrides.is_empty() {
            let missing = overrides.keys().map(|path| &path.ident).join(", ");
            bail!("trait impls not found for {self_type}: {missing}");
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
