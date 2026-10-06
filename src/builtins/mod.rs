//! Native functions and built-in types necessary for the most fundamental operations.

mod type_to_const_rintr_type;

use {
    crate::{
        ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, PackageId, STD_PACKAGE_ID, bail,
        builtins::type_to_const_rintr_type::TypeToConstRintrType,
        context::InterpreterContext,
        definitions::{ParameterValue, TraitPath},
        ensure,
        error::{Context, Error, ErrorId, ErrorLevel, Result, WithErrSpan, unsupported},
        execution::{ExecutionContext, MemoryLoad, MemoryRef, MemoryStore, call_function},
        namespace::{TypeNamespaceItem, TypeNamespaceItemKind, Visibility},
        operators::WELL_KNOWN_TRAITS,
        package::Package,
        package_config::PackageConfig,
        package_id::LANGUAGE_PRELUDE_PACKAGE_ID,
        path_resolver::{PathContext, resolve_path_as_module},
        scope_path::{ScopePath, ScopePathComponent},
        type_::{FnType, IntegerType, Type, TypeKey, load_pointee},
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
    pub value: MemoryRef,
}

#[derive(Debug)]
pub struct BuiltinFunctionInput<'a, 'b, 'c> {
    /// The signature this call was made with, fully substituted.
    pub fn_type: &'a FnType,
    /// Values of the function's own generic arguments.
    pub params: &'a [ParameterValue],
    pub arguments: Vec<BuiltinFunctionArgument<'a>>,
    pub output_memory: &'a MemoryRef,
    pub call_span: &'a Span,
    pub context: &'a mut ExecutionContext<'b, 'c>,
}

impl<'a, 'b, 'c> BuiltinFunctionInput<'a, 'b, 'c> {
    pub fn ensure_arg_count(&self, generics: usize, args: usize) -> Result<()> {
        // Function call normally checks for argument count before the function's
        // implementation is called, so failing here is an internal error.
        ensure!(
            self.params.len() == generics,
            Error::new(
                ErrorId::InvalidNumberOfGenericArguments,
                self.call_span,
                format!(
                    "invalid number of generic arguments: expected {}, provided {}",
                    generics,
                    self.params.len()
                ),
                "wrong number of generic arguments",
                ErrorLevel::Detailed,
            )
        );
        ensure!(
            self.arguments.len() == args,
            Error::new(
                ErrorId::InvalidNumberOfArguments,
                self.call_span,
                format!(
                    "invalid number of arguments: expected {}, provided {}",
                    args,
                    self.arguments.len()
                ),
                "wrong number of arguments",
                ErrorLevel::Detailed,
            )
        );
        Ok(())
    }
}

pub type BuiltinFn =
    Arc<dyn Fn(BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> + Send + Sync>;

/// Create a built-in function with signature `fn(T1) -> T2`.
fn builtin_unary_fn<T1, T2, F>(f: F) -> BuiltinFn
where
    T1: MemoryLoad,
    T2: MemoryStore,
    F: Fn(&T1) -> T2 + Send + Sync + 'static,
{
    Arc::new(move |input| {
        input.ensure_arg_count(0, 1)?;
        let arg1 = &input.arguments[0];
        let arg1_value = arg1.value.load_value::<T1>()?;

        let output = f(&arg1_value);
        input.output_memory.store_and_clone(&output)
    })
}

/// Create a built-in function with signature `fn(&T1) -> T2`.
fn builtin_unary_ref_fn<T1, T2, F>(f: F) -> BuiltinFn
where
    T1: MemoryLoad,
    T2: MemoryStore,
    F: Fn(&T1) -> T2 + Send + Sync + 'static,
{
    Arc::new(move |input| {
        input.ensure_arg_count(0, 1)?;
        let arg1 = &input.arguments[0];
        let arg1_ptr = arg1.value.load_value::<usize>()?;
        let arg1_size = size_of::<T1>();
        let arg1_target = input.context.memory().load_ref(arg1_ptr, arg1_size)?;
        let arg1_value = arg1_target.load_value::<T1>()?;
        let output = f(&arg1_value);
        input.output_memory.store_and_clone(&output)
    })
}

/// Create a built-in function with signature `fn(T1, T2) -> T3`.
fn builtin_binary_fn<T1, T2, T3, F>(f: F) -> BuiltinFn
where
    T1: MemoryLoad,
    T2: MemoryLoad,
    T3: MemoryStore,
    F: Fn(&T1, &T2) -> T3 + Send + Sync + 'static,
{
    Arc::new(move |input| {
        input.ensure_arg_count(0, 2)?;
        let arg1 = &input.arguments[0];
        let arg1_value = arg1.value.load_value::<T1>()?;

        let arg2 = &input.arguments[1];
        let arg2_value = arg2.value.load_value::<T2>()?;

        let output = f(&arg1_value, &arg2_value);
        input.output_memory.store_and_clone(&output)
    })
}

/// Create a built-in function with signature `fn(&T1, &T2) -> T3`.
fn builtin_binary_ref_fn<T1, T2, T3, F>(f: F) -> BuiltinFn
where
    T1: MemoryLoad,
    T2: MemoryLoad,
    T3: MemoryStore,
    F: Fn(&T1, &T2) -> T3 + Send + Sync + 'static,
{
    Arc::new(move |input| {
        input.ensure_arg_count(0, 2)?;

        let arg1 = &input.arguments[0];
        let arg1_ptr = arg1.value.load_value::<usize>()?;
        let arg1_size = size_of::<T1>();
        let arg1_target = input.context.memory().load_ref(arg1_ptr, arg1_size)?;
        let arg1_value = arg1_target.load_value::<T1>().with_err_span(&arg1.span)?;

        let arg2 = &input.arguments[1];
        let arg2_ptr = arg2.value.load_value::<usize>()?;
        let arg2_size = size_of::<T2>();
        let arg2_target = input.context.memory().load_ref(arg2_ptr, arg2_size)?;
        let arg2_value = arg2_target.load_value::<T2>().with_err_span(&arg2.span)?;

        let output = f(&arg1_value, &arg2_value);
        input.output_memory.store_and_clone(&output)
    })
}

/// Create a built-in function with signature `fn(&mut T1, T2)`.
///
/// `f` computes the new value from the old one; it is written back through the reference.
/// The output is `()`, so there is nothing to store into `output_memory`: it is zero-sized,
/// and the caller discards the returned ref anyway.
fn builtin_binary_assign_fn<T1, T2, F>(f: F) -> BuiltinFn
where
    T1: MemoryLoad + MemoryStore,
    T2: MemoryLoad,
    F: Fn(&T1, &T2) -> T1 + Send + Sync + 'static,
{
    Arc::new(move |input| {
        input.ensure_arg_count(0, 2)?;

        let arg1 = &input.arguments[0];
        let arg1_ptr = arg1.value.load_value::<usize>()?;
        let arg1_size = size_of::<T1>();
        let arg1_target = input.context.memory().load_ref(arg1_ptr, arg1_size)?;
        let arg1_value = arg1_target.load_value::<T1>().with_err_span(&arg1.span)?;

        let arg2 = &input.arguments[1];
        let arg2_value = arg2.value.load_value::<T2>()?;

        arg1_target.store_value(&f(&arg1_value, &arg2_value))?;
        Ok(input.output_memory.clone())
    })
}

/// Which trait implementation an override is for, as a shape rather than exact types.
///
/// An impl's parameters are erased to [`TypeKey::Any`] where they are generic, so
/// `impl<T> SliceIndex<[T]> for usize` is `SliceIndex<Slice(Any)>` -- not equal to any
/// concrete `Type` an override could name. Matching on the shape reaches it, while still
/// telling it apart from `SliceIndex<str> for usize` and `SliceIndex<ByteStr> for usize`.
///
/// A const argument has no `TypeKey`, so it is `None`: matched positionally, not by value.
type TraitImplShape = (TraitPath, Vec<Option<TypeKey>>);

fn impl_shape(trait_path: &TraitPath, params: &[ParameterValue]) -> TraitImplShape {
    (
        trait_path.clone(),
        params
            .iter()
            .map(|param| param.as_type().map(TypeKey::of))
            .collect(),
    )
}

/// A record of a trait implementation that should be overrided.
struct TraitImplOverride {
    trait_path: TraitPath,
    trait_params: Vec<Type>,
    self_type: Type,
    methods: Vec<(&'static str, BuiltinFn)>,
}

impl TraitImplOverride {
    fn shape(&self) -> TraitImplShape {
        (
            self.trait_path.clone(),
            self.trait_params
                .iter()
                .map(|t| Some(TypeKey::of(t)))
                .collect(),
        )
    }

    /// Override a single method in a trait implementation.
    fn new(
        trait_path: &TraitPath,
        trait_params: Vec<Type>,
        self_type: Type,
        method_name: &'static str,
        f: BuiltinFn,
    ) -> Self {
        Self {
            trait_path: trait_path.clone(),
            trait_params,
            self_type,
            methods: vec![(method_name, f)],
        }
    }

    /// Override multiple methods in a trait implementation.
    fn multi_method(
        trait_path: &TraitPath,
        trait_params: Vec<Type>,
        self_type: Type,
        methods: Vec<(&'static str, BuiltinFn)>,
    ) -> Self {
        Self {
            trait_path: trait_path.clone(),
            trait_params,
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
        T1: MemoryLoad + TypeToConstRintrType,
        T2: MemoryStore,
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
        T1: MemoryLoad + TypeToConstRintrType,
        T2: MemoryStore,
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
        T1: MemoryLoad + TypeToConstRintrType,
        T2: MemoryLoad,
        T3: MemoryStore,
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
        T1: MemoryLoad + TypeToConstRintrType,
        T2: MemoryLoad,
        T3: MemoryStore,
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

    /// Override a single method with signature `fn(&mut T1, T2)` in a trait implementation.
    ///
    /// The `Self` type is `T1`, not a reference to it: the impl being overridden is
    /// `impl AddAssign<T2> for T1`, and only its *method* takes `&mut self`.
    fn binary_assign<T1, T2, F>(
        trait_path: &TraitPath,
        trait_arguments: Vec<Type>,
        method_name: &'static str,
        f: F,
    ) -> Self
    where
        T1: MemoryLoad + MemoryStore + TypeToConstRintrType,
        T2: MemoryLoad,
        F: Fn(&T1, &T2) -> T1 + Send + Sync + 'static,
    {
        Self::new(
            trait_path,
            trait_arguments,
            T1::RINTR_TYPE,
            method_name,
            builtin_binary_assign_fn(f),
        )
    }

    /// Override one of the type's compound assignment implementations, using either the
    /// `checked` or the `wrapping` variant, determined by `overflow_checks`.
    ///
    /// The arithmetic and shift assignments differ only in which trait they belong to and
    /// what they say on overflow, so they share this one constructor rather than repeating
    /// the `add_alt`/`shl_alt` shape ten times over.
    fn assign_alt<T1, T2>(
        trait_path: &'static TraitPath,
        method_name: &'static str,
        overflow_message: &'static str,
        overflow_checks: bool,
        checked: impl Fn(T1, T2) -> Option<T1> + Copy + Send + Sync + 'static,
        wrapping: impl Fn(T1, T2) -> T1 + Copy + Send + Sync + 'static,
    ) -> Self
    where
        T1: MemoryLoad + MemoryStore + TypeToConstRintrType + Copy,
        T2: MemoryLoad + TypeToConstRintrType + Copy,
    {
        let trait_args = vec![T2::RINTR_TYPE];
        if overflow_checks {
            Self::binary_assign(
                trait_path,
                trait_args,
                method_name,
                move |a: &T1, b: &T2| checked(*a, *b).expect(overflow_message),
            )
        } else {
            Self::binary_assign(
                trait_path,
                trait_args,
                method_name,
                move |a: &T1, b: &T2| wrapping(*a, *b),
            )
        }
    }

    /// Override the type's `BitAndAssign` implementation.
    fn bit_and_assign<T>() -> Self
    where
        T: MemoryLoad + MemoryStore + TypeToConstRintrType + BitAnd<Output = T> + Copy,
    {
        Self::binary_assign(
            &WELL_KNOWN_TRAITS.bit_and_assign,
            vec![T::RINTR_TYPE],
            "bitand_assign",
            |a: &T, b: &T| a.bitand(*b),
        )
    }

    /// Override the type's `BitOrAssign` implementation.
    fn bit_or_assign<T>() -> Self
    where
        T: MemoryLoad + MemoryStore + TypeToConstRintrType + BitOr<Output = T> + Copy,
    {
        Self::binary_assign(
            &WELL_KNOWN_TRAITS.bit_or_assign,
            vec![T::RINTR_TYPE],
            "bitor_assign",
            |a: &T, b: &T| a.bitor(*b),
        )
    }

    /// Override the type's `BitXorAssign` implementation.
    fn bit_xor_assign<T>() -> Self
    where
        T: MemoryLoad + MemoryStore + TypeToConstRintrType + BitXor<Output = T> + Copy,
    {
        Self::binary_assign(
            &WELL_KNOWN_TRAITS.bit_xor_assign,
            vec![T::RINTR_TYPE],
            "bitxor_assign",
            |a: &T, b: &T| a.bitxor(*b),
        )
    }

    /// Override the type's `Clone` implementation.
    fn clone<T: MemoryLoad + MemoryStore + TypeToConstRintrType + Clone>() -> Self {
        Self::unary_ref(&WELL_KNOWN_TRAITS.clone, Vec::new(), "clone", |v: &T| {
            v.clone()
        })
    }

    /// Override the type's `PartialEq` implementation.
    fn partial_eq<T: MemoryLoad + MemoryStore + TypeToConstRintrType + PartialEq>() -> Self {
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
    fn partial_ord<T: MemoryLoad + MemoryStore + TypeToConstRintrType + PartialOrd>() -> Self {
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
        T: MemoryLoad + TypeToConstRintrType + BitAnd + Copy,
        <T as BitAnd>::Output: MemoryStore,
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
        T: MemoryLoad + TypeToConstRintrType + BitOr + Copy,
        <T as BitOr>::Output: MemoryStore,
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
        T: MemoryLoad + TypeToConstRintrType + BitXor + Copy,
        <T as BitXor>::Output: MemoryStore,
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
        T: MemoryLoad + TypeToConstRintrType + Not + Copy,
        <T as Not>::Output: MemoryStore,
    {
        Self::unary(&WELL_KNOWN_TRAITS.not, Vec::new(), "not", |a: &T| a.not())
    }

    /// Override the type's `Div<Self>` implementation.
    fn div<T>() -> Self
    where
        T: MemoryLoad + TypeToConstRintrType + Div + Copy,
        <T as Div>::Output: MemoryStore,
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
        T: MemoryLoad + MemoryStore + TypeToConstRintrType + Copy,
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
        T: MemoryLoad + MemoryStore + TypeToConstRintrType + Copy,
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
        T: MemoryLoad + MemoryStore + TypeToConstRintrType + Copy,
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
        T: MemoryLoad + MemoryStore + TypeToConstRintrType + Copy,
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
        T: MemoryLoad + MemoryStore + TypeToConstRintrType + Copy,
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
        T1: MemoryLoad + MemoryStore + TypeToConstRintrType + Copy,
        T2: MemoryLoad + MemoryStore + TypeToConstRintrType + Copy,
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
        T1: MemoryLoad + MemoryStore + TypeToConstRintrType + Copy,
        T2: MemoryLoad + MemoryStore + TypeToConstRintrType + Copy,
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
        T: MemoryLoad + MemoryStore + TypeToConstRintrType + Copy,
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

/// Check that every path in [`WELL_KNOWN_TRAITS`] names the module its trait is *defined*
/// in, rather than one that re-exports it.
///
/// A re-export path still resolves -- the re-exporting scope's namespace holds the item --
/// so a wrong path fails silently rather than loudly: [`TraitRequest::Path`] compares a path
/// for equality against the canonical one an impl carries, and so simply matches nothing.
/// That is how the `*Assign` and `Index` paths stayed wrong while looking fine.
///
/// [`TraitRequest::Path`]: crate::packages::TraitRequest::Path
fn validate_well_known_trait_paths(context: &InterpreterContext) -> Result<()> {
    let mut wrong = Vec::new();
    for (name, path) in WELL_KNOWN_TRAITS.all() {
        match context.scopes.trait_item(path) {
            Ok(item) if item.trait_path() == path => {}
            Ok(item) => wrong.push(format!(
                "`{name}`: declared as `{path}`, but the trait is defined at `{}`",
                item.trait_path()
            )),
            Err(err) => wrong.push(format!("`{name}`: `{path}` does not resolve: {err}")),
        }
    }
    ensure!(
        wrong.is_empty(),
        ErrorLevel::Detailed,
        "invalid well-known trait paths:\n{}",
        wrong.join("\n")
    );
    Ok(())
}

fn override_fn(
    context: &mut InterpreterContext,
    path: &str,
    f: impl Fn(BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> + Send + Sync + 'static,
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
        context.definitions().into(),
        &package_id.root_scope_path(),
        &syn_path,
        PathContext::Regular,
        ErrorLevel::Detailed,
    )?;
    let fn_item = context
        .scopes
        .scope_mut(&parent_scope_path)?
        .value_namespace
        .get_mut(&last.value().ident)
        .context(ErrorLevel::Detailed, "invalid fn path: item not found")?
        .kind
        .as_function_mut()
        .context(ErrorLevel::Detailed, "invalid fn path: not a function")?
        .clone();
    fn_item.modify_definition(
        context.definitions(),
        ErrorLevel::Detailed,
        |fn_definition| {
            fn_definition.set_builtin(Some(Arc::new(f)));
            tracing::trace!(
                "successfully overriden function `{}`",
                fn_definition.fn_scope_path()
            );
            Ok(())
        },
    )
}

/// Trait impls the compiler generates rather than `core` declaring them.
///
/// `Pointee` is `#[rustc_deny_explicit_impl]`: `rustc` knows every type's metadata and writes
/// the impls itself, so there is nothing in the source to load. Only the slice one is here --
/// a thin pointer's `Metadata = ()` would need a blanket impl, which would then be ambiguous
/// with this one, and nothing asks for it yet.
const COMPILER_GENERATED_IMPLS: &str = "\
impl<T> crate::ptr::Pointee for [T] {
    type Metadata = usize;
}
impl<T: crate::marker::Sized> crate::ptr::Pointee for T {
    type Metadata = ();
}
";

/// Register the impls `rustc` generates, into `core` where they belong.
///
/// Called alongside [`override_builtins`], and for the same reason: a package restored from
/// the cache has not been through impl registration.
pub fn register_compiler_generated_impls(context: &mut InterpreterContext) -> Result<()> {
    context.load_str_from_source(
        &CORE_PACKAGE_ID.root_scope_path(),
        "rintr_generated.rs",
        COMPILER_GENERATED_IMPLS,
    )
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
    ub_checks: bool,
) -> Result<()> {
    validate_well_known_trait_paths(context)?;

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
                // Compound assignments:
                TraitImplOverride::assign_alt::<$ty, $ty>(
                    &WELL_KNOWN_TRAITS.add_assign,
                    "add_assign",
                    "attempt to add with overflow",
                    overflow_checks,
                    <$ty>::checked_add,
                    <$ty>::wrapping_add,
                ),
                TraitImplOverride::assign_alt::<$ty, $ty>(
                    &WELL_KNOWN_TRAITS.sub_assign,
                    "sub_assign",
                    "attempt to subtract with overflow",
                    overflow_checks,
                    <$ty>::checked_sub,
                    <$ty>::wrapping_sub,
                ),
                TraitImplOverride::assign_alt::<$ty, $ty>(
                    &WELL_KNOWN_TRAITS.mul_assign,
                    "mul_assign",
                    "attempt to multiply with overflow",
                    overflow_checks,
                    <$ty>::checked_mul,
                    <$ty>::wrapping_mul,
                ),
                TraitImplOverride::assign_alt::<$ty, $ty>(
                    &WELL_KNOWN_TRAITS.div_assign,
                    "div_assign",
                    "attempt to divide by zero or with overflow",
                    overflow_checks,
                    <$ty>::checked_div,
                    <$ty>::wrapping_div,
                ),
                TraitImplOverride::assign_alt::<$ty, $ty>(
                    &WELL_KNOWN_TRAITS.rem_assign,
                    "rem_assign",
                    "attempt to calculate the remainder with a divisor of zero",
                    overflow_checks,
                    <$ty>::checked_rem,
                    <$ty>::wrapping_rem,
                ),
                TraitImplOverride::assign_alt::<$ty, $ty>(
                    &WELL_KNOWN_TRAITS.shl_assign,
                    "shl_assign",
                    "attempt to shift left with overflow",
                    overflow_checks,
                    |a, b| u32::try_from(b).ok().and_then(|b| <$ty>::checked_shl(a, b)),
                    |a, b| <$ty>::wrapping_shl(a, b as u32),
                ),
                TraitImplOverride::assign_alt::<$ty, $ty>(
                    &WELL_KNOWN_TRAITS.shr_assign,
                    "shr_assign",
                    "attempt to shift right with overflow",
                    overflow_checks,
                    |a, b| u32::try_from(b).ok().and_then(|b| <$ty>::checked_shr(a, b)),
                    |a, b| <$ty>::wrapping_shr(a, b as u32),
                ),
                TraitImplOverride::bit_and_assign::<$ty>(),
                TraitImplOverride::bit_or_assign::<$ty>(),
                TraitImplOverride::bit_xor_assign::<$ty>(),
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
                        TraitImplOverride::assign_alt::<$ty, i32>(
                            &WELL_KNOWN_TRAITS.shl_assign,
                            "shl_assign",
                            "attempt to shift left with overflow",
                            overflow_checks,
                            |a, b| u32::try_from(b).ok().and_then(|b| <$ty>::checked_shl(a, b)),
                            |a, b| <$ty>::wrapping_shl(a, b as u32),
                        ),
                        TraitImplOverride::assign_alt::<$ty, i32>(
                            &WELL_KNOWN_TRAITS.shr_assign,
                            "shr_assign",
                            "attempt to shift right with overflow",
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

    let mut overrides: Vec<TraitImplOverride> = vec![
        TraitImplOverride::clone::<bool>(),
        TraitImplOverride::partial_eq::<bool>(),
        TraitImplOverride::partial_ord::<bool>(),
        TraitImplOverride::bit_and::<bool>(),
        TraitImplOverride::bit_or::<bool>(),
        TraitImplOverride::bit_xor::<bool>(),
        TraitImplOverride::bit_and_assign::<bool>(),
        TraitImplOverride::bit_or_assign::<bool>(),
        TraitImplOverride::bit_xor_assign::<bool>(),
        TraitImplOverride::not::<bool>(),
        TraitImplOverride::div::<f32>(),
    ];
    overrides.extend(signed_integer_builtins!(i8));
    overrides.extend(signed_integer_builtins!(i16));
    overrides.extend(signed_integer_builtins!(i32));
    overrides.extend(signed_integer_builtins!(i64));
    overrides.extend(signed_integer_builtins!(i128));
    overrides.extend(signed_integer_builtins!(isize));
    overrides.extend(integer_builtins!(u8));
    overrides.extend(integer_builtins!(u16));
    overrides.extend(integer_builtins!(u32));
    overrides.extend(integer_builtins!(u64));
    overrides.extend(integer_builtins!(u128));
    overrides.extend(integer_builtins!(usize));

    // `impl<T, I> Index<I> for [T]` delegates to `SliceIndex::index(index, self)`, and
    // `<usize as SliceIndex<[T]>>::index` is `&(*slice)[self]` -- indexing a slice asking a
    // trait to index a slice. Somewhere in that loop the operation has to be performed
    // rather than delegated, and this is the outermost point where it can be: overriding
    // here leaves every `SliceIndex` impl running its own real code.
    for (trait_path, method) in [
        (&WELL_KNOWN_TRAITS.index, "index"),
        (&WELL_KNOWN_TRAITS.index_mut, "index_mut"),
    ] {
        overrides.push(TraitImplOverride::new(
            trait_path,
            vec![Type::Infer],
            Type::new_slice(Type::Infer),
            method,
            Arc::new(index_by_usize),
        ));
    }
    let mut overrides_map = IndexMap::<Type, IndexMap<TraitImplShape, TraitImplOverride>>::new();
    for override_ in overrides {
        let old = overrides_map
            .entry(override_.self_type.clone())
            .or_default()
            .insert(override_.shape(), override_);
        if let Some(old) = old {
            bail!(
                ErrorLevel::Detailed,
                "duplicate override: `impl {}<{}> for {}`",
                old.trait_path.ident,
                old.trait_params.iter().format(", "),
                old.self_type
            );
        }
    }

    #[allow(clippy::iter_over_hash_type, reason = "order doesn't matter")]
    for (self_type, mut overrides) in overrides_map {
        let definitions = context.definitions();
        let impls = definitions.trait_impls_for_type(&CORE_PACKAGE_ID, &self_type)?;
        for impl_ in impls {
            if let Some(override_) = overrides.swap_remove(&impl_shape(
                impl_.trait_path(),
                impl_.trait_instance().params(),
            )) {
                impl_.modify_resolved(context.definitions(), ErrorLevel::Detailed, |resolved| {
                    for (name, f) in override_.methods {
                        resolved
                            .method_mut(name)?
                            .as_function_mut()
                            .set_builtin(Some(f));
                    }
                    Ok(())
                })?;
            }
        }
        if !overrides.is_empty() {
            let existing = context
                .definitions()
                .trait_impls_for_type(&CORE_PACKAGE_ID, &self_type)?
                .map(|impl_| format!("`{}`", impl_.trait_instance()))
                .join(", ");
            let missing = overrides
                .values()
                .map(|override_| {
                    format!(
                        "`{}<{}>`",
                        override_.trait_path,
                        override_.trait_params.iter().format(", ")
                    )
                })
                .join(", ");
            bail!(
                ErrorLevel::Detailed,
                "trait impls not found for `{self_type}`: {missing}\nexisting impls: {existing}"
            );
        }
    }

    override_fn(context, "core::intrinsics::size_of", |input| {
        input.ensure_arg_count(1, 0)?;
        let output = input.params[0]
            .as_type()
            .context(ErrorLevel::Detailed, "expected type parameter")
            .or_err_span(input.call_span)?
            .byte_size(input.context.definitions)
            .or_err_span(input.call_span)?;
        input.output_memory.store_and_clone(&output)
    })?;
    override_fn(context, "core::intrinsics::align_of", |input| {
        input.output_memory.store_and_clone::<usize>(&1)
    })?;
    // `core` reaches this through both of its gates: `check_language_ub` ends in
    // `&& intrinsics::ub_checks()`, and `check_library_ub` is a re-export of it. Left to its
    // own source the intrinsic falls back to a body of `{ true }`, so every precondition
    // check in `core` runs -- which a release build of the same code would not do.
    override_fn(context, "core::intrinsics::ub_checks", move |input| {
        input.output_memory.store_and_clone::<bool>(&ub_checks)
    })?;
    override_fn(context, "core::intrinsics::ctpop", ctpop)?;
    override_fn(context, "core::intrinsics::unchecked_sub", unchecked_sub)?;
    override_fn(
        context,
        "core::intrinsics::const_eval_select",
        const_eval_select,
    )?;
    override_fn(
        context,
        "core::intrinsics::aggregate_raw_ptr",
        aggregate_raw_ptr,
    )?;
    override_fn(context, "core::ptr::drop_in_place", drop_in_place)?;
    override_fn(context, "core::intrinsics::transmute", transmute)?;
    override_fn(context, "core::intrinsics::transmute_unchecked", transmute)?;

    Ok(())
}

/// The element count and stride of the slice or array `type_` points at.
fn indexed_length_and_stride(
    type_: Option<&Type>,
    memory: &MemoryRef,
    context: &ExecutionContext<'_, '_>,
) -> Result<(usize, usize)> {
    let target = type_
        .and_then(Type::pointee)
        .context(ErrorLevel::Detailed, "expected a reference argument")?;
    let layout = target.memory_layout(context.definitions)?;
    let layout = layout
        .kind
        .as_array()
        .with_context(ErrorLevel::Detailed, || format!("cannot index `{target}`"))?;
    // A slice pointer is wide, so its count is the word after the address.
    let count = match layout.len {
        Some(len) => len,
        None => memory
            .slice(size_of::<usize>()..2 * size_of::<usize>())?
            .load_value::<usize>()?,
    };
    Ok((count, layout.stride))
}

/// The address of element `index`, bounds-checked against `count`.
fn element_address(
    address: usize,
    index: usize,
    count: usize,
    stride: usize,
    span: &Span,
) -> Result<usize> {
    ensure!(
        index < count,
        Error::new(
            ErrorId::IndexOutOfBounds,
            span,
            format!("index out of bounds: the len is {count} but the index is {index}"),
            "out of bounds",
            ErrorLevel::Detailed,
        )
    );
    Ok(address + index * stride)
}

/// `<[T] as Index<I>>::index` and `<[T] as IndexMut<I>>::index_mut`.
///
/// Only `usize` is handled. A range indexes through the `SliceIndex` impls, which need
/// `slice_get_unchecked` rather than this.
fn index_by_usize(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(0, 2)?;
    let index_type = input.fn_type.arguments().get(1);
    ensure!(
        index_type == Some(&Type::USIZE),
        unsupported(
            input.call_span,
            format!(
                "indexing a slice by `{}`",
                index_type.map_or_else(|| "?".to_owned(), Type::to_string)
            ),
            ErrorLevel::Detailed,
        )
    );
    let slice = &input.arguments[0].value;
    let index = input.arguments[1].value.load_value::<usize>()?;
    let (count, stride) =
        indexed_length_and_stride(input.fn_type.arguments().first(), slice, input.context)
            .or_err_span(input.call_span)?;
    let address = slice.slice(..size_of::<usize>())?.load_value::<usize>()?;
    let address = element_address(address, index, count, stride, input.call_span)?;
    input.output_memory.store_and_clone(&address)
}

fn ctpop(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 1)?;
    let type_ = &input.params[0];
    let type_ = type_
        .as_type()
        .context(ErrorLevel::Detailed, "expected type parameter")
        .or_err_span(input.call_span)?;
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

    let output: u32 = match type_ {
        IntegerType::I8 => arg1.value.load_value::<i8>()?.count_ones(),
        IntegerType::I16 => arg1.value.load_value::<i16>()?.count_ones(),
        IntegerType::I32 => arg1.value.load_value::<i32>()?.count_ones(),
        IntegerType::I64 => arg1.value.load_value::<i64>()?.count_ones(),
        IntegerType::I128 => arg1.value.load_value::<i128>()?.count_ones(),
        IntegerType::U8 => arg1.value.load_value::<u8>()?.count_ones(),
        IntegerType::U16 => arg1.value.load_value::<u16>()?.count_ones(),
        IntegerType::U32 => arg1.value.load_value::<u32>()?.count_ones(),
        IntegerType::U64 => arg1.value.load_value::<u64>()?.count_ones(),
        IntegerType::U128 => arg1.value.load_value::<u128>()?.count_ones(),
        IntegerType::ISize => arg1.value.load_value::<isize>()?.count_ones(),
        IntegerType::USize => arg1.value.load_value::<usize>()?.count_ones(),
    };

    input.output_memory.store_and_clone(&output)
}

fn const_eval_select(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(4, 3)?;
    let args_type = input.params[0]
        .as_type()
        .context(ErrorLevel::Detailed, "expected type parameter")
        .or_err_span(input.call_span)?
        .as_tuple()
        .context(
            ErrorLevel::Detailed,
            "invalid argument type: args is not tuple",
        )?;
    let args = &input.arguments[0].value;
    let _called_in_const = &input.arguments[1];
    let called_at_rt = &input.arguments[2].value;

    let args_layout = Type::Tuple(args_type.clone())
        .memory_layout(input.context.definitions)
        .or_err_span(input.call_span)?;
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
            .collect(),
        input.output_memory,
        input.call_span,
    )
}

/// `aggregate_raw_ptr(data, meta)` intrinsic: assemble a pointer from its parts.
///
/// A pointer is its address followed by its metadata, so the two arguments laid end to end
/// already are the result: nothing for a thin pointer, whose `Metadata = ()` occupies no
/// bytes, and the element count for a pointer to a slice. This is what makes
/// `ptr::from_raw_parts` and `slice_from_raw_parts` work; `rustc` lowers it to a cast.
fn aggregate_raw_ptr(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(3, 2)?;
    let values = input
        .arguments
        .iter()
        .map(|argument| argument.value.clone())
        .collect_vec();
    let expected_size = values.iter().map(MemoryRef::len).sum::<usize>();
    if input.output_memory.len() != expected_size {
        bail!(Error::new(
            ErrorId::InvalidMonomorphization,
            input.call_span,
            format!(
                "invalid monomorphization of `aggregate_raw_ptr` intrinsic: \
                 a pointer of {} bytes cannot be assembled from {expected_size} bytes",
                input.output_memory.len(),
            ),
            "size mismatch",
            ErrorLevel::Detailed,
        ));
    }
    input.output_memory.set_from_multiple(&values)?;
    Ok(input.output_memory.clone())
}

/// `drop_in_place(to_drop)`: run the necessary drop actions for the value the pointer points at.
///
/// `core` declares it as a function that calls itself, so we have to override it.
fn drop_in_place(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 1)?;
    let target = input.params[0]
        .as_type()
        .context(ErrorLevel::Detailed, "expected type parameter")
        .or_err_span(input.call_span)?;
    // A pointer to a slice is wide, and following it yields the `[T; n]`,
    // which is what makes dropping the elements of a slice possible.
    let (memory, target) =
        load_pointee(&input.arguments[0].value, target, input.context.definitions)
            .or_err_span(input.call_span)?;
    input
        .context
        .call_drop_code(&memory, &target, input.call_span)?;
    Ok(input.output_memory.clone())
}

fn transmute(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(2, 1)?;
    let src_type = &input.params[0];
    let dst_type = &input.params[1];
    let src_type = src_type
        .as_type()
        .context(ErrorLevel::Detailed, "expected type parameter")
        .or_err_span(input.call_span)?;
    let dst_type = dst_type
        .as_type()
        .context(ErrorLevel::Detailed, "expected type parameter")
        .or_err_span(input.call_span)?;
    let src_size = src_type
        .byte_size(input.context.definitions)
        .or_err_span(input.call_span)?;
    let dst_size = dst_type
        .byte_size(input.context.definitions)
        .or_err_span(input.call_span)?;
    if src_size != dst_size {
        bail!(Error::new(
            ErrorId::InvalidMonomorphization,
            input.call_span,
            format!(
                "invalid transmute from `{src_type}` ({src_size} bytes) \
                 to `{dst_type}` ({dst_size} bytes)"
            ),
            "size mismatch",
            ErrorLevel::Detailed,
        ));
    }
    let arg = &input.arguments[0].value;
    input.output_memory.set_from(arg)?;
    Ok(input.output_memory.clone())
}

fn unchecked_sub(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(1, 2)?;
    let type_ = &input.params[0];
    let type_ = type_
        .as_type()
        .context(ErrorLevel::Detailed, "expected type parameter")
        .or_err_span(input.call_span)?;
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

    let arg1 = &input.arguments[0].value;
    let arg2 = &input.arguments[1].value;

    fn unchecked_sub_impl<T: MemoryLoad + MemoryStore + Copy>(
        arg1: &MemoryRef,
        arg2: &MemoryRef,
        checked: impl Fn(T, T) -> Option<T>,
        output_memory: &MemoryRef,
    ) -> Result<MemoryRef> {
        let arg1 = arg1.load_value::<T>()?;
        let arg2 = arg2.load_value::<T>()?;
        let output = checked(arg1, arg2).context(
            ErrorLevel::Detailed,
            "overflow in `unchecked_sub` intrinsic",
        )?;
        output_memory.store_and_clone(&output)
    }

    match type_ {
        IntegerType::I8 => {
            unchecked_sub_impl::<i8>(arg1, arg2, i8::checked_sub, input.output_memory)
        }
        IntegerType::I16 => {
            unchecked_sub_impl::<i16>(arg1, arg2, i16::checked_sub, input.output_memory)
        }
        IntegerType::I32 => {
            unchecked_sub_impl::<i32>(arg1, arg2, i32::checked_sub, input.output_memory)
        }
        IntegerType::I64 => {
            unchecked_sub_impl::<i64>(arg1, arg2, i64::checked_sub, input.output_memory)
        }
        IntegerType::I128 => {
            unchecked_sub_impl::<i128>(arg1, arg2, i128::checked_sub, input.output_memory)
        }
        IntegerType::U8 => {
            unchecked_sub_impl::<u8>(arg1, arg2, u8::checked_sub, input.output_memory)
        }
        IntegerType::U16 => {
            unchecked_sub_impl::<u16>(arg1, arg2, u16::checked_sub, input.output_memory)
        }
        IntegerType::U32 => {
            unchecked_sub_impl::<u32>(arg1, arg2, u32::checked_sub, input.output_memory)
        }
        IntegerType::U64 => {
            unchecked_sub_impl::<u64>(arg1, arg2, u64::checked_sub, input.output_memory)
        }
        IntegerType::U128 => {
            unchecked_sub_impl::<u128>(arg1, arg2, u128::checked_sub, input.output_memory)
        }
        IntegerType::ISize => {
            unchecked_sub_impl::<isize>(arg1, arg2, isize::checked_sub, input.output_memory)
        }
        IntegerType::USize => {
            unchecked_sub_impl::<usize>(arg1, arg2, usize::checked_sub, input.output_memory)
        }
    }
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
        context.scopes.scope_mut(&scope_path)?.type_namespace.add(
            &Ident::new(name, Span::call_site()),
            TypeNamespaceItem {
                kind: TypeNamespaceItemKind::PrimitiveType(type_),
                visibility: Visibility::Public,
            },
        )?;
        context.scopes.add_scope(
            &scope_path,
            ScopePathComponent::Type(Ident::new(name, span.clone())),
        )?;
    }

    Ok(())
}
