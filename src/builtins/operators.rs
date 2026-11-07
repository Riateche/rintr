use {
    crate::{
        CORE_PACKAGE_ID, bail,
        builtins::{
            BuiltinFn, BuiltinFunctionInput, type_to_const_rintr_type::TypeToConstRintrType,
        },
        context::InterpreterContext,
        definitions::{FunctionDefinition, ParameterValue, TraitPath},
        ensure,
        error::{Context, Error, ErrorId, ErrorLevel, Result, WithErrSpan},
        execution::{ExecutionContext, MemoryLoad, MemoryRef, MemoryStore},
        type_::{PointerType, Type, TypeKey, pointer_byte_size},
        well_known::WELL_KNOWN,
    },
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    std::{
        cmp::Ordering,
        ops::{BitAnd, BitOr, BitXor, Not},
        sync::Arc,
    },
};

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
            &WELL_KNOWN.traits.bit_and_assign,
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
            &WELL_KNOWN.traits.bit_or_assign,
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
            &WELL_KNOWN.traits.bit_xor_assign,
            vec![T::RINTR_TYPE],
            "bitxor_assign",
            |a: &T, b: &T| a.bitxor(*b),
        )
    }

    /// Override the type's `Clone` implementation.
    fn clone<T: MemoryLoad + MemoryStore + TypeToConstRintrType + Clone>() -> Self {
        Self::unary_ref(&WELL_KNOWN.traits.clone, Vec::new(), "clone", |v: &T| {
            v.clone()
        })
    }

    /// Override the type's `PartialEq` implementation.
    fn partial_eq<T: MemoryLoad + MemoryStore + TypeToConstRintrType + PartialEq>() -> Self {
        Self::multi_method(
            &WELL_KNOWN.traits.partial_eq,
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
            &WELL_KNOWN.traits.partial_ord,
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
            &WELL_KNOWN.traits.bit_and,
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
            &WELL_KNOWN.traits.bit_or,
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
            &WELL_KNOWN.traits.bit_xor,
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
        Self::unary(&WELL_KNOWN.traits.not, Vec::new(), "not", |a: &T| a.not())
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
        let trait_ = &WELL_KNOWN.traits.add;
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
        let trait_ = &WELL_KNOWN.traits.sub;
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
        let trait_ = &WELL_KNOWN.traits.mul;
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
        let trait_ = &WELL_KNOWN.traits.div;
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
        let trait_ = &WELL_KNOWN.traits.rem;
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
        let trait_ = &WELL_KNOWN.traits.shl;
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
        let trait_ = &WELL_KNOWN.traits.shr;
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
        let trait_ = &WELL_KNOWN.traits.neg;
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
pub fn override_operators(context: &mut InterpreterContext, overflow_checks: bool) -> Result<()> {
    WELL_KNOWN.validate(context)?;

    /// The four shift impls `core` writes for one left-hand side against every
    /// right-hand side.
    ///
    /// `core` declares a shift for all 12x12 integer pairs, each in terms of the shift
    /// being resolved, so every pair needs an override and not just the ones whose
    /// operands agree -- `1u64 << 3u8` recurses as readily as `1u64 << 3u64`.
    macro_rules! shift_builtins {
        ($lhs:ty, $($rhs:ty),*) => {
            [$(
                TraitImplOverride::shl_alt::<$lhs, $rhs>(
                    overflow_checks,
                    |a, b| u32::try_from(b).ok().and_then(|b| <$lhs>::checked_shl(a, b)),
                    |a, b| <$lhs>::wrapping_shl(a, b as u32),
                ),
                TraitImplOverride::shr_alt::<$lhs, $rhs>(
                    overflow_checks,
                    |a, b| u32::try_from(b).ok().and_then(|b| <$lhs>::checked_shr(a, b)),
                    |a, b| <$lhs>::wrapping_shr(a, b as u32),
                ),
                TraitImplOverride::assign_alt::<$lhs, $rhs>(
                    &WELL_KNOWN.traits.shl_assign,
                    "shl_assign",
                    "attempt to shift left with overflow",
                    overflow_checks,
                    |a, b| u32::try_from(b).ok().and_then(|b| <$lhs>::checked_shl(a, b)),
                    |a, b| <$lhs>::wrapping_shl(a, b as u32),
                ),
                TraitImplOverride::assign_alt::<$lhs, $rhs>(
                    &WELL_KNOWN.traits.shr_assign,
                    "shr_assign",
                    "attempt to shift right with overflow",
                    overflow_checks,
                    |a, b| u32::try_from(b).ok().and_then(|b| <$lhs>::checked_shr(a, b)),
                    |a, b| <$lhs>::wrapping_shr(a, b as u32),
                ),
            )*]
        };
    }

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
                // Compound assignments:
                TraitImplOverride::assign_alt::<$ty, $ty>(
                    &WELL_KNOWN.traits.add_assign,
                    "add_assign",
                    "attempt to add with overflow",
                    overflow_checks,
                    <$ty>::checked_add,
                    <$ty>::wrapping_add,
                ),
                TraitImplOverride::assign_alt::<$ty, $ty>(
                    &WELL_KNOWN.traits.sub_assign,
                    "sub_assign",
                    "attempt to subtract with overflow",
                    overflow_checks,
                    <$ty>::checked_sub,
                    <$ty>::wrapping_sub,
                ),
                TraitImplOverride::assign_alt::<$ty, $ty>(
                    &WELL_KNOWN.traits.mul_assign,
                    "mul_assign",
                    "attempt to multiply with overflow",
                    overflow_checks,
                    <$ty>::checked_mul,
                    <$ty>::wrapping_mul,
                ),
                TraitImplOverride::assign_alt::<$ty, $ty>(
                    &WELL_KNOWN.traits.div_assign,
                    "div_assign",
                    "attempt to divide by zero or with overflow",
                    overflow_checks,
                    <$ty>::checked_div,
                    <$ty>::wrapping_div,
                ),
                TraitImplOverride::assign_alt::<$ty, $ty>(
                    &WELL_KNOWN.traits.rem_assign,
                    "rem_assign",
                    "attempt to calculate the remainder with a divisor of zero",
                    overflow_checks,
                    <$ty>::checked_rem,
                    <$ty>::wrapping_rem,
                ),
                TraitImplOverride::bit_and_assign::<$ty>(),
                TraitImplOverride::bit_or_assign::<$ty>(),
                TraitImplOverride::bit_xor_assign::<$ty>(),
            ]
            .into_iter()
            .chain(shift_builtins!(
                $ty, u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize
            ))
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

    /// The operator impls `core` writes for a float type in terms of the operator itself.
    ///
    /// There is no `checked`/`wrapping` pair to pick between as there is for the integers:
    /// a float saturates to an infinity rather than panicking, so `overflow_checks` has
    /// nothing to say here. Floats have no `Ord`, no bit operators and no shifts, and
    /// `PartialOrd::partial_cmp` is written in terms of `<=` and `>=`, so overriding
    /// `lt`/`le`/`gt`/`ge` reaches it too.
    macro_rules! float_builtins {
        ($ty:ty) => {
            [
                TraitImplOverride::partial_eq::<$ty>(),
                TraitImplOverride::partial_ord::<$ty>(),
                TraitImplOverride::binary(
                    &WELL_KNOWN.traits.add,
                    vec![<$ty>::RINTR_TYPE],
                    "add",
                    |a: &$ty, b: &$ty| *a + *b,
                ),
                TraitImplOverride::binary(
                    &WELL_KNOWN.traits.sub,
                    vec![<$ty>::RINTR_TYPE],
                    "sub",
                    |a: &$ty, b: &$ty| *a - *b,
                ),
                TraitImplOverride::binary(
                    &WELL_KNOWN.traits.mul,
                    vec![<$ty>::RINTR_TYPE],
                    "mul",
                    |a: &$ty, b: &$ty| *a * *b,
                ),
                TraitImplOverride::binary(
                    &WELL_KNOWN.traits.div,
                    vec![<$ty>::RINTR_TYPE],
                    "div",
                    |a: &$ty, b: &$ty| *a / *b,
                ),
                TraitImplOverride::binary(
                    &WELL_KNOWN.traits.rem,
                    vec![<$ty>::RINTR_TYPE],
                    "rem",
                    |a: &$ty, b: &$ty| *a % *b,
                ),
                TraitImplOverride::unary(&WELL_KNOWN.traits.neg, Vec::new(), "neg", |a: &$ty| -*a),
                TraitImplOverride::binary_assign(
                    &WELL_KNOWN.traits.add_assign,
                    vec![<$ty>::RINTR_TYPE],
                    "add_assign",
                    |a: &$ty, b: &$ty| *a + *b,
                ),
                TraitImplOverride::binary_assign(
                    &WELL_KNOWN.traits.sub_assign,
                    vec![<$ty>::RINTR_TYPE],
                    "sub_assign",
                    |a: &$ty, b: &$ty| *a - *b,
                ),
                TraitImplOverride::binary_assign(
                    &WELL_KNOWN.traits.mul_assign,
                    vec![<$ty>::RINTR_TYPE],
                    "mul_assign",
                    |a: &$ty, b: &$ty| *a * *b,
                ),
                TraitImplOverride::binary_assign(
                    &WELL_KNOWN.traits.div_assign,
                    vec![<$ty>::RINTR_TYPE],
                    "div_assign",
                    |a: &$ty, b: &$ty| *a / *b,
                ),
                TraitImplOverride::binary_assign(
                    &WELL_KNOWN.traits.rem_assign,
                    vec![<$ty>::RINTR_TYPE],
                    "rem_assign",
                    |a: &$ty, b: &$ty| *a % *b,
                ),
            ]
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
        TraitImplOverride::partial_eq::<char>(),
        TraitImplOverride::partial_ord::<char>(),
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
    overrides.extend(float_builtins!(f32));
    overrides.extend(float_builtins!(f64));

    // `Ord::cmp` and `PartialOrd::partial_cmp` for pointers
    // are written in terms of `<` and `==` rather
    // than themselves, so overriding those reaches them; `Eq` has no methods. `PartialEq`
    // here declares only `eq` -- the inherited default `ne` is `!self.eq(other)`, which
    // routes through the override on its own.
    for is_mutable in [false, true] {
        let pointer = Type::Pointer(PointerType::new(Type::Infer, is_mutable));
        overrides.push(TraitImplOverride::new(
            &WELL_KNOWN.traits.partial_eq,
            vec![pointer.clone()],
            pointer.clone(),
            "eq",
            pointer_comparison(Ordering::is_eq),
        ));
        overrides.push(TraitImplOverride::multi_method(
            &WELL_KNOWN.traits.partial_ord,
            vec![pointer.clone()],
            pointer,
            vec![
                ("lt", pointer_comparison(Ordering::is_lt)),
                ("le", pointer_comparison(Ordering::is_le)),
                ("gt", pointer_comparison(Ordering::is_gt)),
                ("ge", pointer_comparison(Ordering::is_ge)),
            ],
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

    Ok(())
}

/// One of the five comparisons `core` leaves to be built in for `*const T` and `*mut T`.
///
/// A pointer compares as its address paired with its metadata: [`std::ptr::eq`] is
/// documented as being what `==` does, and it tests the metadata too -- `ptr::addr_eq`
/// exists precisely because `==` does not ignore it. A thin pointer has no metadata word,
/// so the pair collapses to the address and one comparison serves both widths.
///
/// `T` belongs to the impl rather than the method, so the method itself is generic over
/// nothing -- as with [`index_by_usize`].
fn pointer_comparison(verdict: fn(Ordering) -> bool) -> BuiltinFn {
    Arc::new(move |input| {
        input.ensure_arg_count(0, 2)?;
        let ordering = pointer_key(&input, 0)?.cmp(&pointer_key(&input, 1)?);
        input.output_memory.store_and_clone(&verdict(ordering))
    })
}

/// The `(address, metadata)` pair of the pointer argument `index` refers to.
///
/// The argument is a `&*const T`, so the pointer itself has to be read through it; how wide
/// it is belongs to `T`, which the fully substituted signature carries.
fn pointer_key(
    input: &BuiltinFunctionInput<'_, '_, '_>,
    index: usize,
) -> Result<(usize, Option<usize>)> {
    let target = input
        .fn_type
        .arguments()
        .get(index)
        .and_then(Type::pointee)
        .and_then(Type::pointee)
        .context(ErrorLevel::Detailed, "expected a reference to a pointer")?;
    let width = pointer_byte_size(target);
    let argument = &input.arguments[index];
    let address = argument.value.load_value::<usize>()?;
    let pointer = input.context.memory().load_ref(address, width)?;
    let word = size_of::<usize>();
    Ok((
        pointer.slice(..word)?.load_value::<usize>()?,
        if width > word {
            Some(pointer.slice(word..2 * word)?.load_value::<usize>()?)
        } else {
            None
        },
    ))
}

/// Install a builtin on a function as it is instantiated, for the instantiations that need
/// one.
///
/// Called by [`FunctionDefinition::substitute_params`] on every instantiation it computes,
/// and memoized with it. Unlike the overrides installed by [`override_operators`], which
/// replace a function outright, this leaves the function running its own code everywhere
/// except where the builtin is needed.
pub fn override_function_substitution(function: &mut FunctionDefinition) {
    if function.builtin().is_some() {
        return;
    }
    let Some(trait_instance) = function.trait_instance() else {
        return;
    };
    let trait_path = trait_instance.trait_().trait_path();

    // `impl<T, I> Index<I> for [T]` and its `IndexMut` counterpart.
    // It delegates to `SliceIndex::index(index, self)`, and
    // `<usize as SliceIndex<[T]>>::index` is `&(*slice)[self]` --
    // indexing a slice asking a trait to index a slice.
    // Somewhere in that loop the operation has to be performed rather than delegated,
    // and this is the outermost point where it can be.
    //
    // Only `I = usize` is built in: a range runs the real `index`,
    // and through it its own `SliceIndex` impl, which eventually comes
    // back here with a `usize`.
    if (trait_path == &WELL_KNOWN.traits.index || trait_path == &WELL_KNOWN.traits.index_mut)
        && function.fn_scope_path().package_id() == &*CORE_PACKAGE_ID
        && matches!(function.self_type(), Some(Type::Slice(_)))
        && trait_instance.params().first() == Some(&ParameterValue::Type(Type::USIZE))
    {
        function.set_builtin(Some(Arc::new(index_by_usize)));
    }
}

/// `<[T] as Index<usize>>::index` and `<[T] as IndexMut<usize>>::index_mut`.
fn index_by_usize(input: BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> {
    input.ensure_arg_count(0, 2)?;
    let slice = &input.arguments[0].value;
    let index = input.arguments[1].value.load_value::<usize>()?;
    let (count, stride) =
        indexed_length_and_stride(input.fn_type.arguments().first(), slice, input.context)
            .or_err_span(input.call_span)?;
    let address = slice.slice(..size_of::<usize>())?.load_value::<usize>()?;
    let address = element_address(address, index, count, stride, input.call_span)?;
    input.output_memory.store_and_clone(&address)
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
