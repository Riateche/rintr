use {
    crate::{
        method::{Method, MethodKind::Builtin},
        scope::ScopePath,
        trait_::{TraitDefinition, TraitImpl},
        type_::Type,
        value::{TypeToConstRintrType, Value, ValueBox},
    },
    proc_macro2::Span,
    std::rc::Rc,
    syn::Ident,
};

fn trait_impl_unary_method<T, Out, F>(method_name: &str, f: F) -> Method
where
    T: Value + TypeToConstRintrType + 'static,
    Out: Value + TypeToConstRintrType + 'static,
    F: Fn(&T) -> Out + 'static,
{
    Method {
        self_type: T::RINTR_TYPE.clone(),
        trait_: None,
        receiver_type: Some(T::RINTR_TYPE.clone()),
        name: Ident::new(method_name, Span::call_site()),
        arguments: vec![],
        return_type: Out::RINTR_TYPE,
        kind: Builtin(Rc::new(move |args| {
            assert_eq!(args.len(), 1);
            let (span, arg) = &args[0];
            Ok(arg.with(span, |arg| {
                let arg = arg.downcast_ref::<T>().expect("value type mismatch");
                ValueBox::new(f(arg))
            })?)
        })),
    }
}

fn trait_impl_binary_method<T1, T2, Out, F>(method_name: &str, f: F) -> Method
where
    T1: Value + TypeToConstRintrType + 'static,
    T2: Value + TypeToConstRintrType + 'static,
    Out: Value + TypeToConstRintrType + 'static,
    F: Fn(&T1, &T2) -> Out + 'static,
{
    Method {
        self_type: T1::RINTR_TYPE.clone(),
        trait_: None,
        receiver_type: Some(T1::RINTR_TYPE.clone()),
        name: Ident::new(method_name, Span::call_site()),
        arguments: vec![T2::RINTR_TYPE],
        return_type: Out::RINTR_TYPE,
        kind: Builtin(Rc::new(move |args| {
            assert_eq!(args.len(), 2);
            let (span1, arg1) = &args[0];
            let (span2, arg2) = &args[1];
            let arg1 = arg1.borrow().map_err(|err| err.with_span(span1))?;
            let arg1 = arg1.downcast_ref::<T1>().expect("value type mismatch");
            let arg2 = arg2.borrow().map_err(|err| err.with_span(span2))?;
            let arg2 = arg2.downcast_ref::<T2>().expect("value type mismatch");
            Ok(ValueBox::new(f(arg1, arg2)))
        })),
    }
}

fn binary_trait_impl<T1, T2, Out, F>(trait_: &TraitDefinition, method_name: &str, f: F) -> TraitImpl
where
    T1: Value + TypeToConstRintrType + 'static,
    T2: Value + TypeToConstRintrType + 'static,
    Out: Value + TypeToConstRintrType + 'static,
    F: Fn(&T1, &T2) -> Out + 'static,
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
    F: Fn(&T) -> Out + 'static,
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
        syn_item: Rc::new(syn::parse_str(code).expect("failed to parse builtin trait")),
    }
}

pub fn builtin_trait_impls(overflow_checks: bool) -> Vec<TraitImpl> {
    let mut trait_impls = Vec::new();
    let add = trait_(
        "core::ops",
        r#"
pub trait Add<Rhs = Self> {
    type Output;

    #[must_use = "this returns the result of the operation, without modifying the original"]
    fn add(self, rhs: Rhs) -> Self::Output;
}
"#,
    );

    let sub = trait_(
        "core::ops",
        r#"
pub trait Sub<Rhs = Self> {
    type Output;

    #[must_use = "this returns the result of the operation, without modifying the original"]
    fn sub(self, rhs: Rhs) -> Self::Output;
}
"#,
    );
    let bitand = trait_(
        "core::ops",
        r#"
pub trait BitAnd<Rhs = Self> {
    type Output;
    #[must_use]
    fn bitand(self, rhs: Rhs) -> Self::Output;
}"#,
    );
    let bitor = trait_(
        "core::ops",
        r#"
pub trait BitOr<Rhs = Self> {
    type Output;
    #[must_use]
    fn bitor(self, rhs: Rhs) -> Self::Output;
}"#,
    );
    let bitxor = trait_(
        "core::ops",
        r#"
pub trait BitXor<Rhs = Self> {
    type Output;
    #[must_use]
    fn bitxor(self, rhs: Rhs) -> Self::Output;
}"#,
    );

    let not = trait_(
        "core::ops",
        r#"
pub trait Not {
    type Output;

    #[must_use]
    fn not(self) -> Self::Output;
}"#,
    );

    let partial_eq = trait_(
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
}"#,
    );

    let partial_ord = trait_(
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
}"#,
    );

    trait_impls.push(binary_trait_impl(
        &bitand,
        "bitand",
        |a: &bool, b: &bool| *a & *b,
    ));

    trait_impls.push(binary_trait_impl(&bitor, "bitor", |a: &bool, b: &bool| {
        *a | *b
    }));

    trait_impls.push(binary_trait_impl(
        &bitxor,
        "bitxor",
        |a: &bool, b: &bool| *a ^ *b,
    ));

    trait_impls.push(unary_trait_impl(&not, "not", |a: &bool| !*a));

    trait_impls.push(TraitImpl {
        type_: Type::Bool,
        trait_: partial_eq.clone(),
        methods: vec![
            trait_impl_binary_method("eq", |a: &bool, b: &bool| *a == *b),
            trait_impl_binary_method("ne", |a: &bool, b: &bool| *a != *b),
        ],
    });

    #[allow(clippy::bool_comparison, reason = "intentional use of PartialOrd impl")]
    trait_impls.push(TraitImpl {
        type_: Type::Bool,
        trait_: partial_ord.clone(),
        methods: vec![
            trait_impl_binary_method("lt", |a: &bool, b: &bool| *a < *b),
            trait_impl_binary_method("le", |a: &bool, b: &bool| *a <= *b),
            trait_impl_binary_method("gt", |a: &bool, b: &bool| *a > *b),
            trait_impl_binary_method("ge", |a: &bool, b: &bool| *a >= *b),
        ],
    });

    if overflow_checks {
        trait_impls.push(binary_trait_impl(&add, "add", |a: &u32, b: &u32| {
            a.checked_add(*b).expect("attempt to add with overflow")
        }));
        trait_impls.push(binary_trait_impl(&sub, "sub", |a: &u32, b: &u32| {
            a.checked_sub(*b)
                .expect("attempt to subtract with overflow")
        }));
    } else {
        trait_impls.push(binary_trait_impl(&add, "add", |a: &u32, b: &u32| {
            a.wrapping_add(*b)
        }));
        trait_impls.push(binary_trait_impl(&sub, "sub", |a: &u32, b: &u32| {
            a.wrapping_sub(*b)
        }));
    }

    trait_impls.push(TraitImpl {
        type_: Type::U32,
        trait_: partial_eq.clone(),
        methods: vec![
            trait_impl_binary_method("eq", |a: &u32, b: &u32| a == b),
            trait_impl_binary_method("ne", |a: &u32, b: &u32| a != b),
        ],
    });

    trait_impls
}

pub fn builtin_methods() -> Vec<Method> {
    vec![]
}
