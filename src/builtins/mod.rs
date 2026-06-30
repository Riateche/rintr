mod trait_definitions;

use {
    crate::{
        builtins::trait_definitions::TraitDefinitions,
        context::InterpreterContext,
        method::{
            Method,
            MethodKind::{self, Builtin},
        },
        operators::WellKnownTraits,
        package::Package,
        package_config::PackageConfig,
        package_id::LANGUAGE_PRELUDE_PACKAGE_ID,
        scope_path::{ScopePath, ScopePathComponent},
        trait_::{TraitDefinition, TraitImpl},
        type_::Type,
        value::{RefValue, TypeToConstRintrType, Value, ValueBox},
    },
    proc_macro2::Span,
    std::sync::Arc,
    syn::Ident,
};

fn builtin_binary_fn<T1, T2, T3, F>(f: F) -> MethodKind
where
    T1: Value,
    T2: Value,
    T3: Value,
    F: Fn(&T1, &T2) -> T3 + Send + Sync + 'static,
{
    MethodKind::Builtin(Arc::new(move |args| {
        assert_eq!(args.len(), 2);
        let (span1, arg1) = &args[0];
        let (span2, arg2) = &args[1];
        let arg1 = arg1.try_read(span1)?;
        let arg1 = arg1.downcast_ref::<T1>().expect("value type mismatch");
        let arg2 = arg2.try_read(span2)?;
        let arg2 = arg2.downcast_ref::<T2>().expect("value type mismatch");
        Ok(ValueBox::new(f(arg1, arg2)))
    }))
}

fn trait_impl_unary_method<T, Out, F>(method_name: &str, f: F) -> Method
where
    T: Value + TypeToConstRintrType + 'static,
    Out: Value + TypeToConstRintrType + 'static,
    F: Fn(&T) -> Out + Send + Sync + 'static,
{
    Method {
        self_type: T::RINTR_TYPE.clone(),
        trait_: None,
        has_receiver_argument: true,
        name: Ident::new(method_name, Span::call_site()),
        arguments: vec![T::RINTR_TYPE.clone()],
        return_type: Out::RINTR_TYPE,
        kind: Builtin(Arc::new(move |args| {
            assert_eq!(args.len(), 1);
            let (span, arg) = &args[0];
            Ok(arg.with(span, |arg| {
                let arg = arg.downcast_ref::<T>().expect("value type mismatch");
                ValueBox::new(f(arg))
            })?)
        })),
    }
}

/// Create a method that accepts arguments by value (like `Add`).
fn trait_impl_binary_method<T1, T2, Out, F>(method_name: &str, f: F) -> Method
where
    T1: Value + TypeToConstRintrType + 'static,
    T2: Value + TypeToConstRintrType + 'static,
    Out: Value + TypeToConstRintrType + 'static,
    F: Fn(&T1, &T2) -> Out + Send + Sync + 'static,
{
    Method {
        self_type: T1::RINTR_TYPE.clone(),
        trait_: None,
        has_receiver_argument: true,
        name: Ident::new(method_name, Span::call_site()),
        arguments: vec![T1::RINTR_TYPE.clone(), T2::RINTR_TYPE],
        return_type: Out::RINTR_TYPE,
        kind: Builtin(Arc::new(move |args| {
            assert_eq!(args.len(), 2);
            let (span1, arg1) = &args[0];
            let (span2, arg2) = &args[1];
            let arg1 = arg1.try_read(span1)?;
            let arg1 = arg1.downcast_ref::<T1>().expect("value type mismatch");
            let arg2 = arg2.try_read(span2)?;
            let arg2 = arg2.downcast_ref::<T2>().expect("value type mismatch");
            Ok(ValueBox::new(f(arg1, arg2)))
        })),
    }
}

/// Create a method that accepts arguments by reference (like `PartialEq`).
fn trait_impl_binary_ref_method<T1, T2, Out, F>(method_name: &str, f: F) -> Method
where
    T1: Value + TypeToConstRintrType + 'static,
    T2: Value + TypeToConstRintrType + 'static,
    Out: Value + TypeToConstRintrType + 'static,
    F: Fn(&T1, &T2) -> Out + Send + Sync + 'static,
{
    Method {
        self_type: T1::RINTR_TYPE.clone(),
        trait_: None,
        has_receiver_argument: true,
        name: Ident::new(method_name, Span::call_site()),
        arguments: vec![Type::new_ref(T1::RINTR_TYPE), Type::new_ref(T2::RINTR_TYPE)],
        return_type: Out::RINTR_TYPE,
        kind: Builtin(Arc::new(move |args| {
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
        })),
    }
}

fn binary_trait_impl<T1, T2, Out, F>(trait_: &TraitDefinition, method_name: &str, f: F) -> TraitImpl
where
    T1: Value + TypeToConstRintrType + 'static,
    T2: Value + TypeToConstRintrType + 'static,
    Out: Value + TypeToConstRintrType + 'static,
    F: Fn(&T1, &T2) -> Out + Send + Sync + 'static,
{
    let method = trait_impl_binary_method(method_name, f);
    TraitImpl::new_builtin(T1::RINTR_TYPE, trait_.clone(), vec![method])
}

fn unary_trait_impl<T, Out, F>(trait_: &TraitDefinition, method_name: &str, f: F) -> TraitImpl
where
    T: Value + TypeToConstRintrType + 'static,
    Out: Value + TypeToConstRintrType + 'static,
    F: Fn(&T) -> Out + Send + Sync + 'static,
{
    let method = trait_impl_unary_method(method_name, f);
    TraitImpl::new_builtin(T::RINTR_TYPE, trait_.clone(), vec![method])
}

fn clone_impl<T>(traits: &TraitDefinitions) -> TraitImpl
where
    T: Value + TypeToConstRintrType + Clone + 'static,
{
    let ref_type = Type::Ref {
        target: Box::new(T::RINTR_TYPE),
    };
    let method = Method {
        self_type: ref_type.clone(),
        trait_: Some(traits.clone.clone()),
        has_receiver_argument: true,
        name: Ident::new("clone", Span::call_site()),
        arguments: vec![ref_type.clone()],
        return_type: T::RINTR_TYPE,
        kind: Builtin(Arc::new(move |args| {
            assert_eq!(args.len(), 1);
            let (span, arg) = &args[0];

            let arg = arg.try_read(span)?;
            let arg = arg.downcast_ref::<RefValue>().expect("value type mismatch");
            let arg_target = arg.target(span)?;
            let arg_target = arg_target.downcast_ref::<T>().expect("value type mismatch");
            Ok(ValueBox::new(T::clone(arg_target)))
        })),
    };
    TraitImpl::new_builtin(T::RINTR_TYPE, traits.clone.clone(), vec![method])
}

fn copy_impl<T>(traits: &TraitDefinitions) -> TraitImpl
where
    T: Value + TypeToConstRintrType + Copy + 'static,
{
    TraitImpl::new_builtin(T::RINTR_TYPE, traits.copy.clone(), vec![])
}

pub fn insert_builtins(context: &mut InterpreterContext) -> anyhow::Result<()> {
    let impls = context.scopes.all_trait_impls(&Type::F32);
    let well_known_traits = WellKnownTraits::new();
    for impl_ in impls {
        if impl_.trait_path() == &well_known_traits.div {
            let mut impl_ = impl_.resolved_mut(context)?;
            impl_.method_mut("div")?.kind = builtin_binary_fn(|a: &f32, b: &f32| *a / *b);
        }
    }

    Ok(())
}

pub fn builtin_trait_impls(overflow_checks: bool) -> Vec<TraitImpl> {
    let mut trait_impls = Vec::new();

    let traits = TraitDefinitions::new();

    trait_impls.push(binary_trait_impl(
        &traits.bit_and,
        "bitand",
        |a: &bool, b: &bool| *a & *b,
    ));

    trait_impls.push(binary_trait_impl(
        &traits.bit_or,
        "bitor",
        |a: &bool, b: &bool| *a | *b,
    ));

    trait_impls.push(binary_trait_impl(
        &traits.bit_xor,
        "bitxor",
        |a: &bool, b: &bool| *a ^ *b,
    ));

    trait_impls.push(unary_trait_impl(&traits.not, "not", |a: &bool| !*a));

    trait_impls.push(clone_impl::<bool>(&traits));
    trait_impls.push(copy_impl::<bool>(&traits));

    macro_rules! add_partial_eq {
        ($type: ty) => {
            trait_impls.push(TraitImpl::new_builtin(
                <$type>::RINTR_TYPE,
                traits.partial_eq.clone(),
                vec![
                    trait_impl_binary_ref_method("eq", |a: &$type, b: &$type| *a == *b),
                    trait_impl_binary_ref_method("ne", |a: &$type, b: &$type| *a != *b),
                ],
            ));
        };
    }

    macro_rules! add_partial_ord {
        ($type: ty) => {
            trait_impls.push(TraitImpl::new_builtin(
                <$type>::RINTR_TYPE,
                traits.partial_ord.clone(),
                vec![
                    trait_impl_binary_ref_method("lt", |a: &$type, b: &$type| *a < *b),
                    trait_impl_binary_ref_method("le", |a: &$type, b: &$type| *a <= *b),
                    trait_impl_binary_ref_method("gt", |a: &$type, b: &$type| *a > *b),
                    trait_impl_binary_ref_method("ge", |a: &$type, b: &$type| *a >= *b),
                ],
            ));
        };
    }

    add_partial_eq!(bool);
    add_partial_ord!(bool);

    macro_rules! add_integer_builtins {
        ($type:ty) => {
            add_partial_eq!($type);
            add_partial_ord!($type);

            trait_impls.push(binary_trait_impl(
                &traits.bit_and,
                "bitand",
                |a: &$type, b: &$type| *a & *b,
            ));
            trait_impls.push(binary_trait_impl(
                &traits.bit_or,
                "bitor",
                |a: &$type, b: &$type| *a | *b,
            ));
            trait_impls.push(binary_trait_impl(
                &traits.bit_xor,
                "bitxor",
                |a: &$type, b: &$type| *a ^ *b,
            ));
            trait_impls.push(unary_trait_impl(&traits.not, "not", |a: &$type| !*a));

            trait_impls.push(clone_impl::<$type>(&traits));
            trait_impls.push(copy_impl::<$type>(&traits));

            if overflow_checks {
                trait_impls.push(binary_trait_impl(
                    &traits.add,
                    "add",
                    |a: &$type, b: &$type| a.checked_add(*b).expect("attempt to add with overflow"),
                ));
                trait_impls.push(binary_trait_impl(
                    &traits.sub,
                    "sub",
                    |a: &$type, b: &$type| {
                        a.checked_sub(*b)
                            .expect("attempt to subtract with overflow")
                    },
                ));
                trait_impls.push(binary_trait_impl(
                    &traits.mul,
                    "mul",
                    |a: &$type, b: &$type| {
                        a.checked_mul(*b)
                            .expect("attempt to multiply with overflow")
                    },
                ));
                trait_impls.push(binary_trait_impl(
                    &traits.div,
                    "div",
                    |a: &$type, b: &$type| {
                        a.checked_div(*b)
                            .expect("attempt to divide by zero or with overflow")
                    },
                ));
                trait_impls.push(binary_trait_impl(
                    &traits.rem,
                    "rem",
                    |a: &$type, b: &$type| {
                        a.checked_rem(*b)
                            .expect("attempt to calculate the remainder with a divisor of zero")
                    },
                ));
                trait_impls.push(binary_trait_impl(
                    &traits.shl,
                    "shl",
                    |a: &$type, b: &$type| {
                        a.checked_shl(*b as u32)
                            .expect("attempt to shift left with overflow")
                    },
                ));
                trait_impls.push(binary_trait_impl(
                    &traits.shr,
                    "shr",
                    |a: &$type, b: &$type| {
                        a.checked_shr(*b as u32)
                            .expect("attempt to shift right with overflow")
                    },
                ));
            } else {
                trait_impls.push(binary_trait_impl(
                    &traits.add,
                    "add",
                    |a: &$type, b: &$type| a.wrapping_add(*b),
                ));
                trait_impls.push(binary_trait_impl(
                    &traits.sub,
                    "sub",
                    |a: &$type, b: &$type| a.wrapping_sub(*b),
                ));
                trait_impls.push(binary_trait_impl(
                    &traits.mul,
                    "mul",
                    |a: &$type, b: &$type| a.wrapping_mul(*b),
                ));
                trait_impls.push(binary_trait_impl(
                    &traits.div,
                    "div",
                    |a: &$type, b: &$type| a.wrapping_div(*b),
                ));
                trait_impls.push(binary_trait_impl(
                    &traits.rem,
                    "rem",
                    |a: &$type, b: &$type| a.wrapping_rem(*b),
                ));
                trait_impls.push(binary_trait_impl(
                    &traits.shl,
                    "shl",
                    |a: &$type, b: &$type| a.wrapping_shl(*b as u32),
                ));
                trait_impls.push(binary_trait_impl(
                    &traits.shr,
                    "shr",
                    |a: &$type, b: &$type| a.wrapping_shr(*b as u32),
                ));
            }
        };
    }

    macro_rules! add_signed_integer_builtins {
        ($type:ty) => {
            add_integer_builtins!($type);

            if overflow_checks {
                trait_impls.push(unary_trait_impl(&traits.neg, "neg", |a: &$type| {
                    a.checked_neg().expect("attempt to negate with overflow")
                }));
            } else {
                trait_impls.push(unary_trait_impl(&traits.neg, "neg", |a: &$type| {
                    a.wrapping_neg()
                }));
            }
        };
    }

    add_signed_integer_builtins!(i8);
    add_signed_integer_builtins!(i16);
    add_signed_integer_builtins!(i32);
    add_signed_integer_builtins!(i64);
    add_signed_integer_builtins!(i128);
    add_signed_integer_builtins!(isize);
    add_integer_builtins!(u8);
    add_integer_builtins!(u16);
    add_integer_builtins!(u32);
    add_integer_builtins!(u64);
    add_integer_builtins!(u128);
    add_integer_builtins!(usize);

    trait_impls
}

pub fn builtin_methods() -> Vec<Method> {
    vec![]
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
