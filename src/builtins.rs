use {
    crate::{
        method::{Method, MethodKind::Builtin},
        scope::ScopePath,
        trait_::{TraitDefinition, TraitImpl},
        type_::Type,
        value::{Ref, RefMut, TypeToConstRintrType, Value, ValueBox},
    },
    proc_macro2::Span,
    std::sync::Arc,
    syn::Ident,
};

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
            let mut arg1_ref = Ref::new(span1, arg1)?;
            let arg1 = arg1_ref.target(span1)?;
            let arg1 = arg1.downcast_ref::<T1>().expect("value type mismatch");
            let mut arg2_ref = Ref::new(span2, arg2)?;
            let arg2 = arg2_ref.target(span2)?;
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
            let mut arg1_ref = RefMut::new(span1, arg1)?;
            let mut arg1 = arg1_ref.target_mut(span1)?;
            let arg1 = arg1.downcast_mut::<Ref>().expect("value type mismatch");
            let arg1_target = arg1.target(span1)?;
            let arg1_target = arg1_target
                .downcast_ref::<T1>()
                .expect("value type mismatch");
            let mut arg2_ref = RefMut::new(span2, arg2)?;
            let mut arg2 = arg2_ref.target_mut(span2)?;
            let arg2 = arg2.downcast_mut::<Ref>().expect("value type mismatch");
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
    TraitImpl {
        type_: T1::RINTR_TYPE,
        trait_: trait_.clone(),
        methods: vec![method],
    }
}

fn unary_trait_impl<T, Out, F>(trait_: &TraitDefinition, method_name: &str, f: F) -> TraitImpl
where
    T: Value + TypeToConstRintrType + 'static,
    Out: Value + TypeToConstRintrType + 'static,
    F: Fn(&T) -> Out + Send + Sync + 'static,
{
    let method = trait_impl_unary_method(method_name, f);
    TraitImpl {
        type_: T::RINTR_TYPE,
        trait_: trait_.clone(),
        methods: vec![method],
    }
}

fn trait_(scope: &str, code: &str) -> TraitDefinition {
    TraitDefinition {
        parent_scope_path: ScopePath::parse_std_module_path(scope).expect("invalid builtin scope"),
        syn_item: Arc::new(syn::parse_str(code).expect("failed to parse builtin trait")),
    }
}

#[expect(dead_code, reason = "not all builtin traits have impls registered yet")]
struct TraitDefinitions {
    pub add: TraitDefinition,
    pub add_assign: TraitDefinition,
    pub async_fn: TraitDefinition,
    pub async_fn_mut: TraitDefinition,
    pub async_fn_once: TraitDefinition,
    pub bit_and: TraitDefinition,
    pub bit_and_assign: TraitDefinition,
    pub bit_or: TraitDefinition,
    pub bit_or_assign: TraitDefinition,
    pub bit_xor: TraitDefinition,
    pub bit_xor_assign: TraitDefinition,
    pub deref: TraitDefinition,
    pub deref_mut: TraitDefinition,
    pub div: TraitDefinition,
    pub div_assign: TraitDefinition,
    pub drop: TraitDefinition,
    pub fn_: TraitDefinition,
    pub fn_mut: TraitDefinition,
    pub fn_once: TraitDefinition,
    pub index: TraitDefinition,
    pub index_mut: TraitDefinition,
    pub mul: TraitDefinition,
    pub mul_assign: TraitDefinition,
    pub neg: TraitDefinition,
    pub not: TraitDefinition,
    pub range_bounds: TraitDefinition,
    pub rem: TraitDefinition,
    pub rem_assign: TraitDefinition,
    pub shl: TraitDefinition,
    pub shl_assign: TraitDefinition,
    pub shr: TraitDefinition,
    pub shr_assign: TraitDefinition,
    pub sub: TraitDefinition,
    pub sub_assign: TraitDefinition,
    pub partial_eq: TraitDefinition,
    pub partial_ord: TraitDefinition,
}

impl TraitDefinitions {
    fn new() -> Self {
        Self {
            add: trait_(
                "core::ops",
                r#"
pub trait Add<Rhs = Self> {
    type Output;

    #[must_use = "this returns the result of the operation, without modifying the original"]
    fn add(self, rhs: Rhs) -> Self::Output;
}
"#,
            ),
            add_assign: trait_(
                "core::ops",
                r#"
pub trait AddAssign<Rhs = Self> {
    fn add_assign(&mut self, rhs: Rhs);
}
"#,
            ),
            async_fn: trait_(
                "core::ops",
                r#"
pub trait AsyncFn<Args>: AsyncFnMut<Args> {
    fn async_call(&self, args: Args) -> Self::Output;
}
"#,
            ),
            async_fn_mut: trait_(
                "core::ops",
                r#"
pub trait AsyncFnMut<Args>: AsyncFnOnce<Args> {
    fn async_call_mut(&mut self, args: Args) -> Self::Output;
}
"#,
            ),
            async_fn_once: trait_(
                "core::ops",
                r#"
pub trait AsyncFnOnce<Args> {
    type Output;

    fn async_call_once(self, args: Args) -> Self::Output;
}
"#,
            ),
            bit_and: trait_(
                "core::ops",
                r#"
pub trait BitAnd<Rhs = Self> {
    type Output;
    #[must_use]
    fn bitand(self, rhs: Rhs) -> Self::Output;
}
"#,
            ),
            bit_and_assign: trait_(
                "core::ops",
                r#"
pub trait BitAndAssign<Rhs = Self> {
    fn bitand_assign(&mut self, rhs: Rhs);
}
"#,
            ),
            bit_or: trait_(
                "core::ops",
                r#"
pub trait BitOr<Rhs = Self> {
    type Output;
    #[must_use]
    fn bitor(self, rhs: Rhs) -> Self::Output;
}
"#,
            ),
            bit_or_assign: trait_(
                "core::ops",
                r#"
pub trait BitOrAssign<Rhs = Self> {
    fn bitor_assign(&mut self, rhs: Rhs);
}
"#,
            ),
            bit_xor: trait_(
                "core::ops",
                r#"
pub trait BitXor<Rhs = Self> {
    type Output;
    #[must_use]
    fn bitxor(self, rhs: Rhs) -> Self::Output;
}
"#,
            ),
            bit_xor_assign: trait_(
                "core::ops",
                r#"
pub trait BitXorAssign<Rhs = Self> {
    fn bitxor_assign(&mut self, rhs: Rhs);
}
"#,
            ),
            deref: trait_(
                "core::ops",
                r#"
pub trait Deref {
    type Target: ?Sized;

    fn deref(&self) -> &Self::Target;
}
"#,
            ),
            deref_mut: trait_(
                "core::ops",
                r#"
pub trait DerefMut: Deref {
    fn deref_mut(&mut self) -> &mut Self::Target;
}
"#,
            ),
            div: trait_(
                "core::ops",
                r#"
pub trait Div<Rhs = Self> {
    type Output;

    #[must_use = "this returns the result of the operation, without modifying the original"]
    fn div(self, rhs: Rhs) -> Self::Output;
}
"#,
            ),
            div_assign: trait_(
                "core::ops",
                r#"
pub trait DivAssign<Rhs = Self> {
    fn div_assign(&mut self, rhs: Rhs);
}
"#,
            ),
            drop: trait_(
                "core::ops",
                r#"
pub trait Drop {
    fn drop(&mut self);
}
"#,
            ),
            fn_: trait_(
                "core::ops",
                r#"
pub trait Fn<Args>: FnMut<Args> {
    fn call(&self, args: Args) -> Self::Output;
}
"#,
            ),
            fn_mut: trait_(
                "core::ops",
                r#"
pub trait FnMut<Args>: FnOnce<Args> {
    fn call_mut(&mut self, args: Args) -> Self::Output;
}
"#,
            ),
            fn_once: trait_(
                "core::ops",
                r#"
pub trait FnOnce<Args> {
    type Output;

    fn call_once(self, args: Args) -> Self::Output;
}
"#,
            ),
            index: trait_(
                "core::ops",
                r#"
pub trait Index<Idx: ?Sized> {
    type Output: ?Sized;

    #[must_use]
    fn index(&self, index: Idx) -> &Self::Output;
}
"#,
            ),
            index_mut: trait_(
                "core::ops",
                r#"
pub trait IndexMut<Idx: ?Sized>: Index<Idx> {
    #[must_use]
    fn index_mut(&mut self, index: Idx) -> &mut Self::Output;
}
"#,
            ),
            mul: trait_(
                "core::ops",
                r#"
pub trait Mul<Rhs = Self> {
    type Output;

    #[must_use = "this returns the result of the operation, without modifying the original"]
    fn mul(self, rhs: Rhs) -> Self::Output;
}
"#,
            ),
            mul_assign: trait_(
                "core::ops",
                r#"
pub trait MulAssign<Rhs = Self> {
    fn mul_assign(&mut self, rhs: Rhs);
}
"#,
            ),
            neg: trait_(
                "core::ops",
                r#"
pub trait Neg {
    type Output;

    #[must_use = "this returns the result of the operation, without modifying the original"]
    fn neg(self) -> Self::Output;
}
"#,
            ),
            not: trait_(
                "core::ops",
                r#"
pub trait Not {
    type Output;

    #[must_use]
    fn not(self) -> Self::Output;
}
"#,
            ),
            range_bounds: trait_(
                "core::ops",
                r#"
pub trait RangeBounds<T: ?Sized> {
    fn start_bound(&self) -> Bound<&T>;
    fn end_bound(&self) -> Bound<&T>;
}
"#,
            ),
            rem: trait_(
                "core::ops",
                r#"
pub trait Rem<Rhs = Self> {
    type Output;

    #[must_use = "this returns the result of the operation, without modifying the original"]
    fn rem(self, rhs: Rhs) -> Self::Output;
}
"#,
            ),
            rem_assign: trait_(
                "core::ops",
                r#"
pub trait RemAssign<Rhs = Self> {
    fn rem_assign(&mut self, rhs: Rhs);
}
"#,
            ),
            shl: trait_(
                "core::ops",
                r#"
pub trait Shl<Rhs = Self> {
    type Output;

    #[must_use = "this returns the result of the operation, without modifying the original"]
    fn shl(self, rhs: Rhs) -> Self::Output;
}
"#,
            ),
            shl_assign: trait_(
                "core::ops",
                r#"
pub trait ShlAssign<Rhs = Self> {
    fn shl_assign(&mut self, rhs: Rhs);
}
"#,
            ),
            shr: trait_(
                "core::ops",
                r#"
pub trait Shr<Rhs = Self> {
    type Output;

    #[must_use = "this returns the result of the operation, without modifying the original"]
    fn shr(self, rhs: Rhs) -> Self::Output;
}
"#,
            ),
            shr_assign: trait_(
                "core::ops",
                r#"
pub trait ShrAssign<Rhs = Self> {
    fn shr_assign(&mut self, rhs: Rhs);
}
"#,
            ),
            sub: trait_(
                "core::ops",
                r#"
pub trait Sub<Rhs = Self> {
    type Output;

    #[must_use = "this returns the result of the operation, without modifying the original"]
    fn sub(self, rhs: Rhs) -> Self::Output;
}
"#,
            ),
            sub_assign: trait_(
                "core::ops",
                r#"
pub trait SubAssign<Rhs = Self> {
    fn sub_assign(&mut self, rhs: Rhs);
}
"#,
            ),
            partial_eq: trait_(
                "core::cmp",
                r#"
pub trait PartialEq<Rhs: PointeeSized = Self>: PointeeSized {
    #[must_use]
    fn eq(&self, other: &Rhs) -> bool;

    #[inline]
    #[must_use]
    fn ne(&self, other: &Rhs) -> bool {
        !self.eq(other)
    }
}
"#,
            ),
            partial_ord: trait_(
                "core::cmp",
                r#"
pub trait PartialOrd<Rhs: PointeeSized = Self>:
    PartialEq<Rhs> + PointeeSized
{
    #[must_use]
    fn partial_cmp(&self, other: &Rhs) -> Option<Ordering>;

    #[inline]
    #[must_use]
    fn lt(&self, other: &Rhs) -> bool {
        self.partial_cmp(other).is_some_and(Ordering::is_lt)
    }

    #[inline]
    #[must_use]
    fn le(&self, other: &Rhs) -> bool {
        self.partial_cmp(other).is_some_and(Ordering::is_le)
    }

    #[inline]
    #[must_use]
    fn gt(&self, other: &Rhs) -> bool {
        self.partial_cmp(other).is_some_and(Ordering::is_gt)
    }

    #[inline]
    #[must_use]
    fn ge(&self, other: &Rhs) -> bool {
        self.partial_cmp(other).is_some_and(Ordering::is_ge)
    }
}
"#,
            ),
        }
    }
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

    macro_rules! add_partial_eq {
        ($type: ty) => {
            trait_impls.push(TraitImpl {
                type_: <$type>::RINTR_TYPE,
                trait_: traits.partial_eq.clone(),
                methods: vec![
                    trait_impl_binary_ref_method("eq", |a: &$type, b: &$type| *a == *b),
                    trait_impl_binary_ref_method("ne", |a: &$type, b: &$type| *a != *b),
                ],
            });
        };
    }

    macro_rules! add_partial_ord {
        ($type: ty) => {
            trait_impls.push(TraitImpl {
                type_: <$type>::RINTR_TYPE,
                trait_: traits.partial_ord.clone(),
                methods: vec![
                    trait_impl_binary_ref_method("lt", |a: &$type, b: &$type| *a < *b),
                    trait_impl_binary_ref_method("le", |a: &$type, b: &$type| *a <= *b),
                    trait_impl_binary_ref_method("gt", |a: &$type, b: &$type| *a > *b),
                    trait_impl_binary_ref_method("ge", |a: &$type, b: &$type| *a >= *b),
                ],
            });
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
