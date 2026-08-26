//! Native functions and built-in types necessary for the most fundamental operations.

use {
    crate::{
        ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, PackageId, STD_PACKAGE_ID, bail,
        context::InterpreterContext,
        definitions::TraitPath,
        ensure,
        error::{Context, Error, ErrorId, ErrorLevel, Result},
        execution::{ExecutionContext, MemoryRef, call_function},
        namespace::{TypeNamespaceItem, TypeNamespaceItemKind, Visibility},
        operators::WELL_KNOWN_TRAITS,
        package::Package,
        package_config::PackageConfig,
        package_id::LANGUAGE_PRELUDE_PACKAGE_ID,
        path_resolver::{PathContext, resolve_path_as_module},
        scope_path::{ScopePath, ScopePathComponent},
        type_::{IntegerType, Type},
        value::{FnValue, RefValue, TupleValue, TypeToConstRintrType, Value, ValueBox},
    },
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    std::{
        any::TypeId,
        borrow::Cow,
        ops::{BitAnd, BitOr, BitXor, Div, Not},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(Debug)]
pub struct BuiltinFunctionArgument<'a> {
    pub span: Cow<'a, Span>,
    pub value: ValueBox,
}

#[derive(Debug)]
pub struct BuiltinFunctionArgument2<'a> {
    pub span: Cow<'a, Span>,
    pub value: MemoryRef,
}

#[derive(Debug)]
pub struct BuiltinFunctionInput<'a, 'b> {
    pub generic_arguments: &'a [Type],
    pub arguments: Vec<BuiltinFunctionArgument<'a>>,
    pub call_span: &'a Span,
    pub context: ExecutionContext<'a, 'b>,
}

impl<'a, 'b> BuiltinFunctionInput<'a, 'b> {
    pub fn ensure_arg_count(&self, generics: usize, args: usize) -> Result<()> {
        // Function call normally checks for argument count before the function's
        // implementation is called, so failing here is an internal error.
        ensure!(
            self.generic_arguments.len() == generics,
            ErrorLevel::Detailed,
            "invalid number of generic arguments: expected {}, provided {}",
            generics,
            self.generic_arguments.len()
        );
        ensure!(
            self.arguments.len() == args,
            ErrorLevel::Detailed,
            "invalid number of generic arguments: expected {}, provided {}",
            args,
            self.arguments.len()
        );
        Ok(())
    }
}

#[derive(Debug)]
pub struct BuiltinFunctionInput2<'a, 'b> {
    pub generic_arguments: &'a [Type],
    pub arguments: Vec<BuiltinFunctionArgument2<'a>>,
    pub output_memory: &'a MemoryRef,
    pub call_span: &'a Span,
    pub context: ExecutionContext<'a, 'b>,
}

pub type BuiltinFn = Arc<dyn Fn(BuiltinFunctionInput<'_, '_>) -> Result<ValueBox> + Send + Sync>;
pub type BuiltinFn2 = Arc<dyn Fn(BuiltinFunctionInput2<'_, '_>) -> Result<MemoryRef> + Send + Sync>;

/// Create a built-in function with signature `fn(T1) -> T2`.
fn builtin_unary_fn<T1, T2, F>(f: F) -> BuiltinFn
where
    T1: Value,
    T2: Value,
    F: Fn(&T1) -> T2 + Send + Sync + 'static,
{
    Arc::new(move |input| {
        input.ensure_arg_count(0, 1)?;
        let arg1 = &input.arguments[0];
        let arg1 = arg1.value.try_read(&arg1.span)?;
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
    Arc::new(move |input| {
        input.ensure_arg_count(0, 1)?;
        let arg1 = &input.arguments[0];
        let arg1_value = arg1.value.try_read(&arg1.span)?;
        let arg1_value = arg1_value
            .downcast_ref::<RefValue>()
            .expect("value type mismatch");
        let arg1_target = arg1_value.target(&arg1.span)?;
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
    Arc::new(move |input| {
        input.ensure_arg_count(0, 2)?;
        let arg1 = &input.arguments[0];
        let arg1 = arg1.value.try_read(&arg1.span)?;
        let arg1 = arg1.downcast_ref::<T1>().expect("value type mismatch");

        let arg2 = &input.arguments[1];
        let arg2 = arg2.value.try_read(&arg2.span)?;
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
    Arc::new(move |input| {
        input.ensure_arg_count(0, 2)?;

        let arg1 = &input.arguments[0];
        let arg1_value = arg1.value.try_read(&arg1.span)?;
        let arg1_value = arg1_value
            .downcast_ref::<RefValue>()
            .expect("value type mismatch");
        let arg1_target = arg1_value.target(&arg1.span)?;
        let arg1_target = arg1_target
            .downcast_ref::<T1>()
            .expect("value type mismatch");

        let arg2 = &input.arguments[1];
        let arg2_value = arg2.value.try_read(&arg2.span)?;
        let arg2_value = arg2_value
            .downcast_ref::<RefValue>()
            .expect("value type mismatch");
        let arg2_target = arg2_value.target(&arg2.span)?;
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

    /// Override the type's `Shl<T2>` implementation, using either `checked` or
    /// `warpping` variant, determined by `overflow_checks` value.
    fn shl_alt<T1, T2>(
        overflow_checks: bool,
        checked: impl Fn(T1, T2) -> Option<T1> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T1, T2) -> T1 + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T1: Value + TypeToConstRintrType + Copy,
        T2: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.shl;
        let trait_args = vec![T2::RINTR_TYPE];
        let method = "shl";
        if overflow_checks {
            Self::binary(trait_, trait_args, method, move |a: &T1, b: &T2| {
                checked(*a, *b).expect("attempt to shift left with overflow")
            })
        } else {
            Self::binary(trait_, trait_args, method, move |a: &T1, b: &T2| {
                wrapping(*a, *b)
            })
        }
    }

    /// Override the type's `Shr<T2>` implementation, using either `checked` or
    /// `warpping` variant, determined by `overflow_checks` value.
    fn shr_alt<T1, T2>(
        overflow_checks: bool,
        checked: impl Fn(T1, T2) -> Option<T1> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T1, T2) -> T1 + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T1: Value + TypeToConstRintrType + Copy,
        T2: Value + TypeToConstRintrType + Copy,
    {
        let trait_ = &WELL_KNOWN_TRAITS.shr;
        let trait_args = vec![T2::RINTR_TYPE];
        let method = "shr";
        if overflow_checks {
            Self::binary(trait_, trait_args, method, move |a: &T1, b: &T2| {
                checked(*a, *b).expect("attempt to shift right with overflow")
            })
        } else {
            Self::binary(trait_, trait_args, method, move |a: &T1, b: &T2| {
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
    f: impl Fn(BuiltinFunctionInput<'_, '_>) -> Result<ValueBox> + Send + Sync + 'static,
) -> Result<()> {
    let mut syn_path =
        syn::parse_str::<syn::Path>(path).context(ErrorLevel::Detailed, "invalid built-in path")?;
    ensure!(
        syn_path.segments.len() >= 2,
        ErrorLevel::Detailed,
        "expected at least 2 path segments"
    );
    let package_id: &PackageId = match syn_path.segments[0].ident.to_string().as_str() {
        "core" => &CORE_PACKAGE_ID,
        "alloc" => &ALLOC_PACKAGE_ID,
        "std" => &STD_PACKAGE_ID,
        _ => bail!(ErrorLevel::Detailed, "invalid path"),
    };
    let last = syn_path
        .segments
        .pop()
        .context(ErrorLevel::Detailed, "empty path")?;

    let parent_scope_path = resolve_path_as_module(
        context,
        &package_id.root_scope_path(),
        &syn_path,
        PathContext::Regular,
        ErrorLevel::Detailed,
    )?;
    let fn_item = context
        .scopes
        .get_mut(&parent_scope_path)?
        .value_namespace
        .get_mut(&last.value().ident)
        .context(ErrorLevel::Detailed, "invalid fn path: item not found")?
        .kind
        .as_function_mut()
        .context(ErrorLevel::Detailed, "invalid fn path: not a function")?
        .clone();
    let mut fn_definition = fn_item.definition_mut(context, ErrorLevel::Detailed)?;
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
pub fn override_builtins(context: &mut InterpreterContext, overflow_checks: bool) -> Result<()> {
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
                TraitImplOverride::shl_alt::<$ty, $ty>(
                    overflow_checks,
                    |a, b| u32::try_from(b).ok().and_then(|b| <$ty>::checked_shl(a, b)),
                    |a, b| <$ty>::wrapping_shl(a, b as u32),
                ),
                TraitImplOverride::shr_alt::<$ty, $ty>(
                    overflow_checks,
                    |a, b| u32::try_from(b).ok().and_then(|b| <$ty>::checked_shr(a, b)),
                    |a, b| <$ty>::wrapping_shr(a, b as u32),
                ),
            ]
            .into_iter()
            .chain({
                if TypeId::of::<$ty>() != TypeId::of::<i32>() {
                    Some([
                        TraitImplOverride::shl_alt::<$ty, i32>(
                            overflow_checks,
                            |a, b| u32::try_from(b).ok().and_then(|b| <$ty>::checked_shl(a, b)),
                            |a, b| <$ty>::wrapping_shl(a, b as u32),
                        ),
                        TraitImplOverride::shr_alt::<$ty, i32>(
                            overflow_checks,
                            |a, b| u32::try_from(b).ok().and_then(|b| <$ty>::checked_shr(a, b)),
                            |a, b| <$ty>::wrapping_shr(a, b as u32),
                        ),
                    ])
                } else {
                    None
                }
                .into_iter()
                .flatten()
            })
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
        IndexMap::<Type, IndexMap<(TraitPath, Vec<Type>), TraitImplOverride>>::new();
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
                ErrorLevel::Detailed,
                "duplicate override: `impl {}<{}> for {}`",
                old.trait_path.ident,
                old.trait_arguments.iter().format(", "),
                old.self_type
            );
        }
    }

    #[allow(clippy::iter_over_hash_type, reason = "order doesn't matter")]
    for (self_type, mut overrides) in overrides_map {
        let impls = context
            .scopes
            .trait_impls_for_type(&CORE_PACKAGE_ID, &self_type)?;
        for impl_ in impls {
            if let Some(override_) = overrides.swap_remove(&(
                impl_.trait_path().clone(),
                impl_.trait_instance().arguments().to_vec(),
            )) {
                let mut resolved = impl_.resolved_mut(context, ErrorLevel::Detailed)?;
                for (name, f) in override_.methods {
                    resolved
                        .method_mut(name)?
                        .as_function_mut()
                        .set_builtin(Some(f));
                }
            }
        }
        if !overrides.is_empty() {
            let existing = context
                .scopes
                .trait_impls_for_type(&CORE_PACKAGE_ID, &self_type)?
                .map(|impl_| format!("`{}`", impl_.trait_instance()))
                .join(", ");
            let missing = overrides
                .keys()
                .map(|(path, args)| format!("`{}<{}>`", path, args.iter().format(", ")))
                .join(", ");
            bail!(
                ErrorLevel::Detailed,
                "trait impls not found for `{self_type}`: {missing}\nexisting impls: {existing}"
            );
        }
    }

    override_fn(context, "core::intrinsics::size_of", |_args| {
        Ok(ValueBox::new(1_usize))
    })?;
    override_fn(context, "core::intrinsics::align_of", |_args| {
        Ok(ValueBox::new(1_usize))
    })?;
    override_fn(context, "core::intrinsics::ctpop", ctpop)?;
    override_fn(context, "core::intrinsics::unchecked_sub", unchecked_sub)?;
    override_fn(
        context,
        "core::intrinsics::const_eval_select",
        const_eval_select,
    )?;
    override_fn(context, "core::intrinsics::transmute", transmute)?;
    override_fn(context, "core::intrinsics::transmute_unchecked", transmute)?;

    Ok(())
}

/// Create a package and scopes for [language prelude](https://doc.rust-lang.org/reference/names/preludes.html#language-prelude).
///
/// See also: [`LANGUAGE_PRELUDE_PACKAGE_ID`] docs.
pub fn register_language_prelude(context: &mut InterpreterContext) -> Result<()> {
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
    for (name, type_) in [
        ("bool", Type::BOOL),
        ("char", Type::CHAR),
        ("i8", Type::I8),
        ("i16", Type::I16),
        ("i32", Type::I32),
        ("i64", Type::I64),
        ("i128", Type::I128),
        ("u8", Type::U8),
        ("u16", Type::U16),
        ("u32", Type::U32),
        ("u64", Type::U64),
        ("u128", Type::U128),
        ("isize", Type::ISIZE),
        ("usize", Type::USIZE),
        ("f32", Type::F32),
        ("f64", Type::F64),
        ("f128", Type::F128),
        ("f16", Type::F16),
        ("str", Type::Str),
    ] {
        context.scopes.get_mut(&scope_path)?.type_namespace.add(
            &Ident::new(name, Span::call_site()),
            TypeNamespaceItem {
                kind: TypeNamespaceItemKind::PrimitiveType(type_),
                visibility: Visibility::Public,
            },
        )?;
        context.scopes.add_scope(
            &scope_path,
            ScopePathComponent::Type(Ident::new(name, span.clone())),
            &span,
        )?;
    }

    Ok(())
}

fn ctpop(input: BuiltinFunctionInput<'_, '_>) -> Result<ValueBox> {
    input.ensure_arg_count(1, 1)?;
    let type_ = &input.generic_arguments[0];
    let type_ = type_
        .as_numeric()
        .and_then(|t| t.as_integer())
        .ok_or_else(|| {
            Error::new(
                ErrorId::InvalidMonomorphization,
                input.call_span,
                format!(
                    "invalid monomorphization of `ctpop` intrinsic: \
                    expected basic integer type, found {}",
                    type_.description_for_error()
                ),
                "invalid generic argument",
                input.context.error_level,
            )
        })?;

    let arg1 = &input.arguments[0];
    let arg1 = arg1.value.try_read(&arg1.span)?;

    let output: u32 = match type_ {
        IntegerType::I8 => arg1
            .downcast_ref::<i8>()
            .context(ErrorLevel::Detailed, "type mismatch")?
            .count_ones(),
        IntegerType::I16 => arg1
            .downcast_ref::<i16>()
            .context(ErrorLevel::Detailed, "type mismatch")?
            .count_ones(),
        IntegerType::I32 => arg1
            .downcast_ref::<i32>()
            .context(ErrorLevel::Detailed, "type mismatch")?
            .count_ones(),
        IntegerType::I64 => arg1
            .downcast_ref::<i64>()
            .context(ErrorLevel::Detailed, "type mismatch")?
            .count_ones(),
        IntegerType::I128 => arg1
            .downcast_ref::<i128>()
            .context(ErrorLevel::Detailed, "type mismatch")?
            .count_ones(),
        IntegerType::U8 => arg1
            .downcast_ref::<u8>()
            .context(ErrorLevel::Detailed, "type mismatch")?
            .count_ones(),
        IntegerType::U16 => arg1
            .downcast_ref::<u16>()
            .context(ErrorLevel::Detailed, "type mismatch")?
            .count_ones(),
        IntegerType::U32 => arg1
            .downcast_ref::<u32>()
            .context(ErrorLevel::Detailed, "type mismatch")?
            .count_ones(),
        IntegerType::U64 => arg1
            .downcast_ref::<u64>()
            .context(ErrorLevel::Detailed, "type mismatch")?
            .count_ones(),
        IntegerType::U128 => arg1
            .downcast_ref::<u128>()
            .context(ErrorLevel::Detailed, "type mismatch")?
            .count_ones(),
        IntegerType::ISize => arg1
            .downcast_ref::<isize>()
            .context(ErrorLevel::Detailed, "type mismatch")?
            .count_ones(),
        IntegerType::USize => arg1
            .downcast_ref::<usize>()
            .context(ErrorLevel::Detailed, "type mismatch")?
            .count_ones(),
    };

    Ok(ValueBox::new(output))
}

fn const_eval_select(input: BuiltinFunctionInput<'_, '_>) -> Result<ValueBox> {
    input.ensure_arg_count(4, 3)?;
    let args = &input.arguments[0];
    let _called_in_const = &input.arguments[1];
    let called_at_rt = &input.arguments[2];

    let args_value = args.value.try_read(&args.span)?;
    let args_value = args_value.downcast_ref::<TupleValue>().context(
        ErrorLevel::Detailed,
        "value type mismatch: args is not tuple",
    )?;

    let called_at_rt = called_at_rt.value.try_read(&called_at_rt.span)?;
    let called_at_rt = called_at_rt.downcast_ref::<FnValue>().context(
        ErrorLevel::Detailed,
        "value type mismatch: called_at_rt is not fn",
    )?;
    ensure!(
        args_value.fields().len() == called_at_rt.0.fn_type().arguments().len(),
        ErrorLevel::Detailed,
        "const_eval_select arg count mismatch"
    );

    call_function(
        &mut { input.context },
        &called_at_rt.0,
        // TODO: find a way to pass by value
        args_value
            .fields()
            .iter()
            .map(|value| (args.span.clone(), value.clone_handle()))
            .collect(),
        input.call_span,
    )
}

fn transmute(input: BuiltinFunctionInput<'_, '_>) -> Result<ValueBox> {
    input.ensure_arg_count(2, 1)?;
    let src_type = &input.generic_arguments[0];
    let dst_type = &input.generic_arguments[1];
    let src_size = src_type
        .byte_size(input.context.interpreter, input.call_span)?
        .with_context(ErrorLevel::Detailed, || {
            format!("unsized type: {}", src_type.description_for_error())
        })?;
    let dst_size = dst_type
        .byte_size(input.context.interpreter, input.call_span)?
        .with_context(ErrorLevel::Detailed, || {
            format!("unsized type: {}", dst_type.description_for_error())
        })?;
    if src_size != dst_size {
        bail!(
            ErrorLevel::Detailed,
            "invalid transmute from `{src_type}` ({src_size} bytes) to `{dst_type}` ({dst_size} bytes)"
        );
    }
    let arg = &input.arguments[0];
    let bytes = arg.value.with(&arg.span, |v| {
        v.to_bytes(input.context.interpreter, &arg.span)
    })??;
    let value = input.generic_arguments[1].value_from_bytes(
        input.context.interpreter,
        input.call_span,
        &bytes,
    )?;
    Ok(ValueBox::from_boxed(value))
}

fn unchecked_sub(input: BuiltinFunctionInput<'_, '_>) -> Result<ValueBox> {
    input.ensure_arg_count(1, 2)?;
    let type_ = &input.generic_arguments[0];
    let type_ = type_
        .as_numeric()
        .and_then(|t| t.as_integer())
        .ok_or_else(|| {
            Error::new(
                ErrorId::InvalidMonomorphization,
                input.call_span,
                format!(
                    "invalid monomorphization of `unchecked_sub` intrinsic: \
                    expected basic integer type, found {}",
                    type_.description_for_error()
                ),
                "invalid generic argument",
                input.context.error_level,
            )
        })?;

    let arg1 = &input.arguments[0];
    let arg1 = arg1.value.try_read(&arg1.span)?;

    let arg2 = &input.arguments[1];
    let arg2 = arg2.value.try_read(&arg2.span)?;

    fn unchecked_sub_impl<T: Value + Copy>(
        arg1: &dyn Value,
        arg2: &dyn Value,
        checked: impl Fn(T, T) -> Option<T>,
    ) -> Result<ValueBox> {
        let arg1 = arg1
            .downcast_ref::<T>()
            .context(ErrorLevel::Detailed, "value type mismatch")?;
        let arg2 = arg2
            .downcast_ref::<T>()
            .context(ErrorLevel::Detailed, "value type mismatch")?;
        let output = checked(*arg1, *arg2).context(
            ErrorLevel::Detailed,
            "overflow in `unchecked_sub` intrinsic",
        )?;
        Ok(ValueBox::new(output))
    }

    match type_ {
        IntegerType::I8 => unchecked_sub_impl::<i8>(&**arg1, &**arg2, i8::checked_sub),
        IntegerType::I16 => unchecked_sub_impl::<i16>(&**arg1, &**arg2, i16::checked_sub),
        IntegerType::I32 => unchecked_sub_impl::<i32>(&**arg1, &**arg2, i32::checked_sub),
        IntegerType::I64 => unchecked_sub_impl::<i64>(&**arg1, &**arg2, i64::checked_sub),
        IntegerType::I128 => unchecked_sub_impl::<i128>(&**arg1, &**arg2, i128::checked_sub),
        IntegerType::U8 => unchecked_sub_impl::<u8>(&**arg1, &**arg2, u8::checked_sub),
        IntegerType::U16 => unchecked_sub_impl::<u16>(&**arg1, &**arg2, u16::checked_sub),
        IntegerType::U32 => unchecked_sub_impl::<u32>(&**arg1, &**arg2, u32::checked_sub),
        IntegerType::U64 => unchecked_sub_impl::<u64>(&**arg1, &**arg2, u64::checked_sub),
        IntegerType::U128 => unchecked_sub_impl::<u128>(&**arg1, &**arg2, u128::checked_sub),
        IntegerType::ISize => unchecked_sub_impl::<isize>(&**arg1, &**arg2, isize::checked_sub),
        IntegerType::USize => unchecked_sub_impl::<usize>(&**arg1, &**arg2, usize::checked_sub),
    }
}
