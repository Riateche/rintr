use {
    crate::{definitions::TraitPath, parser::parse_tokens, scope_path::ScopePath},
    std::sync::LazyLock,
};

fn trait_(path: &str) -> TraitPath {
    let tokens = parse_tokens("<built-in>", path).expect("invalid path");
    let mut path: syn::Path = syn::parse2(tokens).expect("invalid path");
    let last = path.segments.pop().expect("empty path").into_value();

    assert!(last.arguments.is_empty(), "unsupported path arguments");

    TraitPath {
        parent_scope_path: ScopePath::parse_std_module_path_from_syn(&path).unwrap(),
        ident: last.ident.clone(),
    }
}

pub static WELL_KNOWN_TRAITS: LazyLock<WellKnownTraits> = LazyLock::new(WellKnownTraits::new);

#[expect(dead_code)]
pub struct WellKnownTraits {
    pub add: TraitPath,
    pub add_assign: TraitPath,
    pub async_fn: TraitPath,
    pub async_fn_mut: TraitPath,
    pub async_fn_once: TraitPath,
    pub bit_and: TraitPath,
    pub bit_and_assign: TraitPath,
    pub bit_or: TraitPath,
    pub bit_or_assign: TraitPath,
    pub bit_xor: TraitPath,
    pub bit_xor_assign: TraitPath,
    pub deref: TraitPath,
    pub deref_mut: TraitPath,
    pub div: TraitPath,
    pub div_assign: TraitPath,
    pub drop: TraitPath,
    pub fn_: TraitPath,
    pub fn_mut: TraitPath,
    pub fn_once: TraitPath,
    pub index: TraitPath,
    pub index_mut: TraitPath,
    pub mul: TraitPath,
    pub mul_assign: TraitPath,
    pub neg: TraitPath,
    pub not: TraitPath,
    pub range_bounds: TraitPath,
    pub rem: TraitPath,
    pub rem_assign: TraitPath,
    pub shl: TraitPath,
    pub shl_assign: TraitPath,
    pub shr: TraitPath,
    pub shr_assign: TraitPath,
    pub sub: TraitPath,
    pub sub_assign: TraitPath,

    pub partial_eq: TraitPath,
    pub partial_ord: TraitPath,

    pub clone: TraitPath,
    pub copy: TraitPath,

    pub tuple: TraitPath,

    pub sized: TraitPath,
    pub pointee_sized: TraitPath,
}

impl WellKnownTraits {
    pub fn new() -> Self {
        Self {
            add: trait_("core::ops::arith::Add"),
            add_assign: trait_("core::ops::AddAssign"),
            async_fn: trait_("core::ops::AsyncFn"),
            async_fn_mut: trait_("core::ops::AsyncFnMut"),
            async_fn_once: trait_("core::ops::AsyncFnOnce"),
            bit_and: trait_("core::ops::bit::BitAnd"),
            bit_and_assign: trait_("core::ops::BitAndAssign"),
            bit_or: trait_("core::ops::bit::BitOr"),
            bit_or_assign: trait_("core::ops::BitOrAssign"),
            bit_xor: trait_("core::ops::bit::BitXor"),
            bit_xor_assign: trait_("core::ops::BitXorAssign"),
            deref: trait_("core::ops::Deref"),
            deref_mut: trait_("core::ops::DerefMut"),
            div: trait_("core::ops::arith::Div"),
            div_assign: trait_("core::ops::DivAssign"),
            drop: trait_("core::ops::Drop"),
            fn_: trait_("core::ops::function::Fn"),
            fn_mut: trait_("core::ops::function::FnMut"),
            fn_once: trait_("core::ops::function::FnOnce"),
            index: trait_("core::ops::Index"),
            index_mut: trait_("core::ops::IndexMut"),
            mul: trait_("core::ops::arith::Mul"),
            mul_assign: trait_("core::ops::MulAssign"),
            neg: trait_("core::ops::arith::Neg"),
            not: trait_("core::ops::bit::Not"),
            range_bounds: trait_("core::ops::RangeBounds"),
            rem: trait_("core::ops::arith::Rem"),
            rem_assign: trait_("core::ops::RemAssign"),
            shl: trait_("core::ops::bit::Shl"),
            shl_assign: trait_("core::ops::bit::ShlAssign"),
            shr: trait_("core::ops::bit::Shr"),
            shr_assign: trait_("core::ops::bit::ShrAssign"),
            sub: trait_("core::ops::arith::Sub"),
            sub_assign: trait_("core::ops::SubAssign"),

            partial_eq: trait_("core::cmp::PartialEq"),
            partial_ord: trait_("core::cmp::PartialOrd"),

            clone: trait_("core::clone::Clone"),
            copy: trait_("core::marker::Copy"),

            tuple: trait_("core::marker::Tuple"),

            sized: trait_("core::marker::Sized"),
            pointee_sized: trait_("core::marker::PointeeSized"),
        }
    }
}
