//! Native functions and built-in types necessary for the most fundamental operations.

use {
    crate::{
        ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, PackageId, STD_PACKAGE_ID,
        context::InterpreterContext,
        definitions::TraitPath,
        name_resolver::{PathContext, resolve_path_as_module},
        operators::WELL_KNOWN_TRAITS,
        package::Package,
        package_config::PackageConfig,
        package_id::LANGUAGE_PRELUDE_PACKAGE_ID,
        scope_path::{ScopePath, ScopePathComponent},
        type_::Type,
        value::{RefValue, TypeToConstRintrType, Value, ValueBox},
    },
    anyhow::{Context, bail, ensure},
    itertools::Itertools,
    proc_macro2::Span,
    std::{
        borrow::Cow,
        collections::HashMap,
        ops::{BitAnd, BitOr, BitXor, Div, Not},
        sync::Arc,
    },
    syn::Ident,
};

pub type BuiltinFn =
    Arc<dyn Fn(&[(Cow<'_, Span>, ValueBox)]) -> anyhow::Result<ValueBox> + Send + Sync>;

/// Create a built-in function with signature `fn(T1) -> T2`.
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

/// Create a built-in function with signature `fn(&T1) -> T2`.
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

/// Create a built-in function with signature `fn(T1, T2) -> T3`.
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

/// Create a built-in function with signature `fn(&T1, &T2) -> T3`.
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

/// A record of a trait implementation that should be overrided.
struct TraitImplOverride {
    trait_path: TraitPath,
    trait_arguments: Vec<Type>,
    self_type: Type,
    methods: Vec<(&'static str, BuiltinFn)>,
}

impl TraitImplOverride {
    /// Override a single method in a trait implementation.
    fn new(
        trait_path: &TraitPath,
        trait_arguments: Vec<Type>,
        self_type: Type,
        method_name: &'static str,
        f: BuiltinFn,
    ) -> Self {
        Self {
            trait_path: trait_path.clone(),
            trait_arguments,
            self_type,
            methods: vec![(method_name, f)],
        }
    }

    /// Override multiple methods in a trait implementation.
    fn multi_method(
        trait_path: &TraitPath,
        trait_arguments: Vec<Type>,
        self_type: Type,
        methods: Vec<(&'static str, BuiltinFn)>,
    ) -> Self {
        Self {
            trait_path: trait_path.clone(),
            trait_arguments,
            self_type,
            methods,
        }
    }

    /// Override a single method with signature `fn(T1) -> T2` in a trait implementation.
    fn unary<T1, T2, F>(
        trait_path: &TraitPath,
        trait_arguments: Vec<Type>,
        method_name: &'static str,
        f: F,
    ) -> Self
    where
        T1: Value + TypeToConstRintrType,
        T2: Value,
        F: Fn(&T1) -> T2 + Send + Sync + 'static,
    {
        Self::new(
            trait_path,
            trait_arguments,
            T1::RINTR_TYPE,
            method_name,
            builtin_unary_fn(f),
        )
    }

    /// Override a single method with signature `fn(&T1) -> T2` in a trait implementation.
    fn unary_ref<T1, T2, F>(
        trait_path: &TraitPath,
        trait_arguments: Vec<Type>,
        method_name: &'static str,
        f: F,
    ) -> Self
    where
        T1: Value + TypeToConstRintrType,
        T2: Value,
        F: Fn(&T1) -> T2 + Send + Sync + 'static,
    {
        Self::new(
            trait_path,
            trait_arguments,
            T1::RINTR_TYPE,
            method_name,
            builtin_unary_ref_fn(f),
        )
    }

    /// Override a single method with signature `fn(T1, T2) -> T3` in a trait implementation.
    fn binary<T1, T2, T3, F>(
        trait_path: &TraitPath,
        trait_arguments: Vec<Type>,
        method_name: &'static str,
        f: F,
    ) -> Self
    where
        T1: Value + TypeToConstRintrType,
        T2: Value,
        T3: Value,
        F: Fn(&T1, &T2) -> T3 + Send + Sync + 'static,
    {
        Self::new(
            trait_path,
            trait_arguments,
            T1::RINTR_TYPE,
            method_name,
            builtin_binary_fn(f),
        )
    }

    /// Override a single method with signature `fn(&T1, &T2) -> T3` in a trait implementation.
    #[expect(dead_code)]
    fn binary_ref<T1, T2, T3, F>(
        trait_path: &TraitPath,
        trait_arguments: Vec<Type>,
        method_name: &'static str,
        f: F,
    ) -> Self
    where
        T1: Value + TypeToConstRintrType,
        T2: Value,
        T3: Value,
        F: Fn(&T1, &T2) -> T3 + Send + Sync + 'static,
    {
        Self::new(
            trait_path,
            trait_arguments,
            T1::RINTR_TYPE,
            method_name,
            builtin_binary_ref_fn(f),
        )
    }

    /// Override the type's `Clone` implementation.
    fn clone<T: Value + TypeToConstRintrType + Clone>() -> Self {
        Self::unary_ref(&WELL_KNOWN_TRAITS.clone, Vec::new(), "clone", |v: &T| {
            v.clone()
        })
    }

    /// Override the type's `PartialEq` implementation.
    fn partial_eq<T: Value + TypeToConstRintrType + PartialEq>() -> Self {
        Self::multi_method(
            &WELL_KNOWN_TRAITS.partial_eq,
            vec![T::RINTR_TYPE],
            T::RINTR_TYPE,
            vec![
                ("eq", builtin_binary_ref_fn(|a: &T, b: &T| a.eq(b))),
                ("ne", builtin_binary_ref_fn(|a: &T, b: &T| a.ne(b))),
            ],
        )
    }

    /// Override the type's `PartialOrd` implementation.
    fn partial_ord<T: Value + TypeToConstRintrType + PartialOrd>() -> Self {
        Self::multi_method(
            &WELL_KNOWN_TRAITS.partial_ord,
            vec![T::RINTR_TYPE],
            T::RINTR_TYPE,
            vec![
                ("lt", builtin_binary_ref_fn(|a: &T, b: &T| a.lt(b))),
                ("le", builtin_binary_ref_fn(|a: &T, b: &T| a.le(b))),
                ("gt", builtin_binary_ref_fn(|a: &T, b: &T| a.gt(b))),
                ("ge", builtin_binary_ref_fn(|a: &T, b: &T| a.ge(b))),
            ],
        )
    }

    /// Override the type's `BitAnd` implementation.
    fn bit_and<T>() -> Self
    where
        T: Value + TypeToConstRintrType + BitAnd + Copy,
        <T as BitAnd>::Output: Value,
    {
        Self::binary(
            &WELL_KNOWN_TRAITS.bit_and,
            vec![T::RINTR_TYPE],
            "bitand",
            |a: &T, b: &T| a.bitand(*b),
        )
    }

    /// Override the type's `BitOr` implementation.
    fn bit_or<T>() -> Self
    where
        T: Value + TypeToConstRintrType + BitOr + Copy,
        <T as BitOr>::Output: Value,
    {
        Self::binary(
            &WELL_KNOWN_TRAITS.bit_or,
            vec![T::RINTR_TYPE],
            "bitor",
            |a: &T, b: &T| a.bitor(*b),
        )
    }

    /// Override the type's `BitXor` implementation.
    fn bit_xor<T>() -> Self
    where
        T: Value + TypeToConstRintrType + BitXor + Copy,
        <T as BitXor>::Output: Value,
    {
        Self::binary(
            &WELL_KNOWN_TRAITS.bit_xor,
            vec![T::RINTR_TYPE],
            "bitxor",
            |a: &T, b: &T| a.bitxor(*b),
        )
    }

    /// Override the type's `Not` implementation.
    fn not<T>() -> Self
    where
        T: Value + TypeToConstRintrType + Not + Copy,
        <T as Not>::Output: Value,
    {
        Self::unary(&WELL_KNOWN_TRAITS.not, Vec::new(), "not", |a: &T| a.not())
    }

    /// Override the type's `Div<Self>` implementation.
    fn div<T>() -> Self
    where
        T: Value + TypeToConstRintrType + Div + Copy,
        <T as Div>::Output: Value,
    {
        Self::binary(
            &WELL_KNOWN_TRAITS.div,
            vec![T::RINTR_TYPE],
            "div",
            |a: &T, b: &T| a.div(*b),
        )
    }

    /// Override the type's `Add<Self>` implementation, using either `checked` or
    /// `warpping` variant, determined by `overflow_checks` value.
    fn add_alt<T>(
        overflow_checks: bool,
        checked: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.add;
        let trait_args = vec![T::RINTR_TYPE];
        let method = "add";
        if overflow_checks {
            Self::binary(trait_, trait_args, method, move |a: &T, b: &T| {
                checked(*a, *b).expect("attempt to add with overflow")
            })
        } else {
            Self::binary(trait_, trait_args, method, move |a: &T, b: &T| {
                wrapping(*a, *b)
            })
        }
    }

    /// Override the type's `Sub<Self>` implementation, using either `checked` or
    /// `warpping` variant, determined by `overflow_checks` value.
    fn sub_alt<T>(
        overflow_checks: bool,
        checked: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.sub;
        let trait_args = vec![T::RINTR_TYPE];
        let method = "sub";
        if overflow_checks {
            Self::binary(trait_, trait_args, method, move |a: &T, b: &T| {
                checked(*a, *b).expect("attempt to subtract with overflow")
            })
        } else {
            Self::binary(trait_, trait_args, method, move |a: &T, b: &T| {
                wrapping(*a, *b)
            })
        }
    }

    /// Override the type's `Mul<Self>` implementation, using either `checked` or
    /// `warpping` variant, determined by `overflow_checks` value.
    fn mul_alt<T>(
        overflow_checks: bool,
        checked: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.mul;
        let trait_args = vec![T::RINTR_TYPE];
        let method = "mul";
        if overflow_checks {
            Self::binary(trait_, trait_args, method, move |a: &T, b: &T| {
                checked(*a, *b).expect("attempt to multiply with overflow")
            })
        } else {
            Self::binary(trait_, trait_args, method, move |a: &T, b: &T| {
                wrapping(*a, *b)
            })
        }
    }

    /// Override the type's `Div<Self>` implementation, using either `checked` or
    /// `warpping` variant, determined by `overflow_checks` value.
    fn div_alt<T>(
        overflow_checks: bool,
        checked: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.div;
        let trait_args = vec![T::RINTR_TYPE];
        let method = "div";
        if overflow_checks {
            Self::binary(trait_, trait_args, method, move |a: &T, b: &T| {
                checked(*a, *b).expect("attempt to divide by zero or with overflow")
            })
        } else {
            Self::binary(trait_, trait_args, method, move |a: &T, b: &T| {
                wrapping(*a, *b)
            })
        }
    }

    /// Override the type's `Rem<Self>` implementation, using either `checked` or
    /// `warpping` variant, determined by `overflow_checks` value.
    fn rem_alt<T>(
        overflow_checks: bool,
        checked: impl Fn(T, T) -> Option<T> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T, T) -> T + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.rem;
        let trait_args = vec![T::RINTR_TYPE];
        let method = "rem";
        if overflow_checks {
            Self::binary(trait_, trait_args, method, move |a: &T, b: &T| {
                checked(*a, *b).expect("attempt to calculate the remainder with a divisor of zero")
            })
        } else {
            Self::binary(trait_, trait_args, method, move |a: &T, b: &T| {
                wrapping(*a, *b)
            })
        }
    }

    /// Override the type's `Shl<Self>` implementation, using either `checked` or
    /// `warpping` variant, determined by `overflow_checks` value.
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
        let trait_args = vec![T::RINTR_TYPE];
        let method = "shl";
        if overflow_checks {
            Self::binary(trait_, trait_args, method, move |a: &T, b: &u32| {
                checked(*a, *b).expect("attempt to shift left with overflow")
            })
        } else {
            Self::binary(trait_, trait_args, method, move |a: &T, b: &u32| {
                wrapping(*a, *b)
            })
        }
    }

    /// Override the type's `Shr<Self>` implementation, using either `checked` or
    /// `warpping` variant, determined by `overflow_checks` value.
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
        let trait_args = vec![T::RINTR_TYPE];
        let method = "shr";
        if overflow_checks {
            Self::binary(trait_, trait_args, method, move |a: &T, b: &u32| {
                checked(*a, *b).expect("attempt to shift right with overflow")
            })
        } else {
            Self::binary(trait_, trait_args, method, move |a: &T, b: &u32| {
                wrapping(*a, *b)
            })
        }
    }

    /// Override the type's `Neg` implementation, using either `checked` or
    /// `warpping` variant, determined by `overflow_checks` value.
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
            Self::unary(trait_, vec![], method, move |a: &T| {
                checked(*a).expect("attempt to negate with overflow")
            })
        } else {
            Self::unary(trait_, vec![], method, move |a: &T| wrapping(*a))
        }
    }
}

fn override_fn(
    context: &mut InterpreterContext,
    path: &str,
    f: impl Fn(&[(Cow<'_, Span>, ValueBox)]) -> anyhow::Result<ValueBox> + Send + Sync + 'static,
) -> anyhow::Result<()> {
    let mut syn_path = syn::parse_str::<syn::Path>(path)?;
    ensure!(
        syn_path.segments.len() >= 2,
        "expected at least 2 path segments"
    );
    let package_id: &PackageId = match syn_path.segments[0].ident.to_string().as_str() {
        "core" => &CORE_PACKAGE_ID,
        "alloc" => &ALLOC_PACKAGE_ID,
        "std" => &STD_PACKAGE_ID,
        _ => bail!("invalid path"),
    };
    let last = syn_path.segments.pop().context("empty path")?;

    let parent_scope_path = resolve_path_as_module(
        context,
        &package_id.root_scope_path(),
        &syn_path,
        PathContext::Declaration,
    )?;
    let fn_item = context
        .scopes
        .get_mut(&parent_scope_path)?
        .value_namespace
        .get_mut(&last.value().ident)
        .context("invalid fn path: item not found")?
        .kind
        .as_function_mut()
        .context("invalid fn path: not a function")?
        .clone();
    let mut fn_definition = fn_item.definition_mut(context)?;
    fn_definition.set_builtin(Some(Arc::new(f)));
    tracing::trace!(
        "successfully overriden function `{}`",
        fn_definition.fn_scope_path()
    );
    Ok(())
}

/// Insert overrides into existing function items in the context.
///
/// This causes the interpreter to call native functions internally,
/// rather than attempting to execute the source code of those functions.
///
/// This can be called multiple times to change the value of `overflow_checks`.
/// Each call will overwrite previous overrides with new ones.
///
/// As built-ins are not serializable, this function should also be called after
/// deserializing packages.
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

    let mut overrides_map =
        HashMap::<Type, HashMap<(TraitPath, Vec<Type>), TraitImplOverride>>::new();
    for override_ in overrides {
        let old = overrides_map
            .entry(override_.self_type.clone())
            .or_default()
            .insert(
                (
                    override_.trait_path.clone(),
                    override_.trait_arguments.clone(),
                ),
                override_,
            );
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
            if let Some(override_) = overrides.remove(&(
                impl_.trait_path().clone(),
                impl_.trait_instance().arguments.clone(),
            )) {
                let mut resolved = impl_.resolved_mut(context)?;
                for (name, f) in override_.methods {
                    resolved
                        .method_mut(name)?
                        .as_function_mut()
                        .set_builtin(Some(f));
                }
            }
        }
        if !overrides.is_empty() {
            let missing = overrides.keys().map(|(path, _args)| &path.ident).join(", ");
            bail!("trait impls not found for {self_type}: {missing}");
        }
    }

    override_fn(context, "core::intrinsics::size_of", |_args| {
        Ok(ValueBox::new(1_usize))
    })?;
    override_fn(context, "core::intrinsics::align_of", |_args| {
        Ok(ValueBox::new(1_usize))
    })?;

    Ok(())
}

/// Create a package and scopes for [language prelude](https://doc.rust-lang.org/reference/names/preludes.html#language-prelude).
///
/// See also: [`LANGUAGE_PRELUDE_PACKAGE_ID`] docs.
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
        "isize", "usize", "f32", "f64", "f128", "f16", "str",
    ] {
        context.scopes.add_scope(
            &scope_path,
            ScopePathComponent::Type(Ident::new(name, span.clone())),
            &span,
        )?;
    }

    Ok(())
}
