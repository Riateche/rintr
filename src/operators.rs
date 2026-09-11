use {
    crate::{
        bail,
        definitions::TraitPath,
        error::{Error, ErrorId, ErrorLevel, Result, unsupported},
        parser::parse_tokens,
        scope_path::ScopePath,
    },
    std::sync::LazyLock,
    syn::BinOp,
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
            deref: trait_("core::ops::deref::Deref"),
            deref_mut: trait_("core::ops::deref::DerefMut"),
            div: trait_("core::ops::arith::Div"),
            div_assign: trait_("core::ops::DivAssign"),
            drop: trait_("core::ops::drop::Drop"),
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

/// Trait and method a binary operator dispatches to, and whether the operands are
/// passed by reference.
pub fn binary_op_to_trait(
    op: &syn::BinOp,
    error_level: ErrorLevel,
) -> Result<(&'static TraitPath, &'static str, bool)> {
    let traits = &WELL_KNOWN_TRAITS;
    let (trait_path, method_name, take_ref) = match op {
        BinOp::Add(_) => (&traits.add, "add", false),
        BinOp::Sub(_) => (&traits.sub, "sub", false),
        BinOp::Mul(_) => (&traits.mul, "mul", false),
        BinOp::Div(_) => (&traits.div, "div", false),
        BinOp::Rem(_) => (&traits.rem, "rem", false),
        BinOp::BitXor(_) => (&traits.bit_xor, "bitxor", false),
        BinOp::BitAnd(_) => (&traits.bit_and, "bitand", false),
        BinOp::BitOr(_) => (&traits.bit_or, "bitor", false),
        BinOp::Shl(_) => (&traits.shl, "shl", false),
        BinOp::Shr(_) => (&traits.shr, "shr", false),
        BinOp::Eq(_) => (&traits.partial_eq, "eq", true),
        BinOp::Ne(_) => (&traits.partial_eq, "ne", true),
        BinOp::Lt(_) => (&traits.partial_ord, "lt", true),
        BinOp::Le(_) => (&traits.partial_ord, "le", true),
        BinOp::Ge(_) => (&traits.partial_ord, "ge", true),
        BinOp::Gt(_) => (&traits.partial_ord, "gt", true),
        BinOp::AddAssign(_) => (&traits.add_assign, "add_assign", false),
        BinOp::SubAssign(_) => (&traits.sub_assign, "sub_assign", false),
        BinOp::MulAssign(_) => (&traits.mul_assign, "mul_assign", false),
        BinOp::DivAssign(_) => (&traits.div_assign, "div_assign", false),
        BinOp::RemAssign(_) => (&traits.rem_assign, "rem_assign", false),
        BinOp::BitXorAssign(_) => (&traits.bit_xor_assign, "bitxor_assign", false),
        BinOp::BitAndAssign(_) => (&traits.bit_and_assign, "bitand_assign", false),
        BinOp::BitOrAssign(_) => (&traits.bit_or_assign, "bitor_assign", false),
        BinOp::ShlAssign(_) => (&traits.shl_assign, "shl_assign", false),
        BinOp::ShrAssign(_) => (&traits.shr_assign, "shr_assign", false),
        BinOp::And(_) | BinOp::Or(_) => {
            bail!(Error::new(
                ErrorId::Internal,
                &op,
                format!("{op:?} is not a trait-based operator"),
                "not a trait-based operator",
                error_level,
            ));
        }
        _ => {
            bail!(unsupported(&op, "binary operation", error_level));
        }
    };

    Ok((trait_path, method_name, take_ref))
}

/// Trait and method a unary operator dispatches to.
pub fn unary_op_to_trait(
    op: &syn::UnOp,
    error_level: ErrorLevel,
) -> Result<(&'static TraitPath, &'static str)> {
    let traits = &WELL_KNOWN_TRAITS;

    let (trait_path, method_name) = match op {
        syn::UnOp::Deref(_) => (&traits.deref, "deref"),
        syn::UnOp::Not(_) => (&traits.not, "not"),
        syn::UnOp::Neg(_) => (&traits.neg, "neg"),
        _ => {
            bail!(unsupported(op, "unary operation", error_level));
        }
    };

    Ok((trait_path, method_name))
}
