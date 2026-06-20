use {
    crate::{scope_path::ScopePath, trait_::TraitDefinition},
    std::sync::Arc,
};

fn trait_(scope: &str, code: &str) -> TraitDefinition {
    TraitDefinition {
        parent_scope_path: ScopePath::parse_std_module_path(scope).expect("invalid builtin scope"),
        syn_item: Arc::new(syn::parse_str(code).expect("failed to parse builtin trait")),
    }
}

#[expect(dead_code, reason = "not all builtin traits have impls registered yet")]
pub struct TraitDefinitions {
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
    pub clone: TraitDefinition,
    pub copy: TraitDefinition,
}

impl TraitDefinitions {
    pub fn new() -> Self {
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
            clone: trait_(
                "core::clone",
                r#"
pub trait Clone: Sized {
    fn clone(&self) -> Self;

    fn clone_from(&mut self, source: &Self)
    where
        Self: [const] Destruct,
    {
        *self = source.clone()
    }
}"#,
            ),
            copy: trait_(
                "core::marker",
                r#"
pub trait Copy: Clone {
    // Empty.
}"#,
            ),
        }
    }
}
