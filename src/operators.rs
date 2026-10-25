use {
    crate::{
        bail,
        definitions::TraitPath,
        error::{Error, ErrorId, ErrorLevel, Result, unsupported},
        parser::parse_tokens,
        scope_path::{ScopePath, ScopePathComponent},
    },
    std::sync::LazyLock,
    syn::BinOp,
};

fn type_(path: &str) -> ScopePath {
    let tokens = parse_tokens("<built-in>", path).expect("invalid path");
    let mut path: syn::Path = syn::parse2(tokens).expect("invalid path");
    let last = path.segments.pop().expect("empty path").into_value();

    assert!(last.arguments.is_empty(), "unsupported path arguments");
    ScopePath::parse_std_module_path_from_syn(&path)
        .unwrap()
        .join(ScopePathComponent::Type(last.ident))
}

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
    pub destruct: TraitPath,
    pub fn_: TraitPath,
    pub fn_mut: TraitPath,
    pub fn_once: TraitPath,
    pub index: TraitPath,
    pub index_mut: TraitPath,
    pub into_iterator: TraitPath,
    pub iterator: TraitPath,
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
    pub meta_sized: TraitPath,
    pub pointee_sized: TraitPath,
    pub try_: TraitPath,
    pub from_residual: TraitPath,
    pub control_flow: ScopePath,
    pub option: ScopePath,
}

impl WellKnownTraits {
    pub fn new() -> Self {
        Self {
            add: trait_("core::ops::arith::Add"),
            add_assign: trait_("core::ops::arith::AddAssign"),
            async_fn: trait_("core::ops::async_function::AsyncFn"),
            async_fn_mut: trait_("core::ops::async_function::AsyncFnMut"),
            async_fn_once: trait_("core::ops::async_function::AsyncFnOnce"),
            bit_and: trait_("core::ops::bit::BitAnd"),
            bit_and_assign: trait_("core::ops::bit::BitAndAssign"),
            bit_or: trait_("core::ops::bit::BitOr"),
            bit_or_assign: trait_("core::ops::bit::BitOrAssign"),
            bit_xor: trait_("core::ops::bit::BitXor"),
            bit_xor_assign: trait_("core::ops::bit::BitXorAssign"),
            deref: trait_("core::ops::deref::Deref"),
            deref_mut: trait_("core::ops::deref::DerefMut"),
            div: trait_("core::ops::arith::Div"),
            div_assign: trait_("core::ops::arith::DivAssign"),
            drop: trait_("core::ops::drop::Drop"),
            destruct: trait_("core::marker::Destruct"),
            fn_: trait_("core::ops::function::Fn"),
            fn_mut: trait_("core::ops::function::FnMut"),
            fn_once: trait_("core::ops::function::FnOnce"),
            index: trait_("core::ops::index::Index"),
            index_mut: trait_("core::ops::index::IndexMut"),
            into_iterator: trait_("core::iter::traits::collect::IntoIterator"),
            iterator: trait_("core::iter::traits::iterator::Iterator"),
            mul: trait_("core::ops::arith::Mul"),
            mul_assign: trait_("core::ops::arith::MulAssign"),
            neg: trait_("core::ops::arith::Neg"),
            not: trait_("core::ops::bit::Not"),
            range_bounds: trait_("core::ops::range::RangeBounds"),
            rem: trait_("core::ops::arith::Rem"),
            rem_assign: trait_("core::ops::arith::RemAssign"),
            shl: trait_("core::ops::bit::Shl"),
            shl_assign: trait_("core::ops::bit::ShlAssign"),
            shr: trait_("core::ops::bit::Shr"),
            shr_assign: trait_("core::ops::bit::ShrAssign"),
            sub: trait_("core::ops::arith::Sub"),
            sub_assign: trait_("core::ops::arith::SubAssign"),

            partial_eq: trait_("core::cmp::PartialEq"),
            partial_ord: trait_("core::cmp::PartialOrd"),

            clone: trait_("core::clone::Clone"),
            copy: trait_("core::marker::Copy"),

            tuple: trait_("core::marker::Tuple"),

            sized: trait_("core::marker::Sized"),
            meta_sized: trait_("core::marker::MetaSized"),
            pointee_sized: trait_("core::marker::PointeeSized"),
            try_: trait_("core::ops::try_trait::Try"),
            from_residual: trait_("core::ops::try_trait::FromResidual"),
            control_flow: type_("core::ops::control_flow::ControlFlow"),
            option: type_("core::option::Option"),
        }
    }

    pub fn all(&self) -> Vec<(&'static str, &TraitPath)> {
        vec![
            ("add", &self.add),
            ("add_assign", &self.add_assign),
            ("async_fn", &self.async_fn),
            ("async_fn_mut", &self.async_fn_mut),
            ("async_fn_once", &self.async_fn_once),
            ("bit_and", &self.bit_and),
            ("bit_and_assign", &self.bit_and_assign),
            ("bit_or", &self.bit_or),
            ("bit_or_assign", &self.bit_or_assign),
            ("bit_xor", &self.bit_xor),
            ("bit_xor_assign", &self.bit_xor_assign),
            ("clone", &self.clone),
            ("copy", &self.copy),
            ("deref", &self.deref),
            ("deref_mut", &self.deref_mut),
            ("div", &self.div),
            ("div_assign", &self.div_assign),
            ("drop", &self.drop),
            ("destruct", &self.destruct),
            ("fn_", &self.fn_),
            ("fn_mut", &self.fn_mut),
            ("fn_once", &self.fn_once),
            ("index", &self.index),
            ("index_mut", &self.index_mut),
            ("into_iterator", &self.into_iterator),
            ("iterator", &self.iterator),
            ("mul", &self.mul),
            ("mul_assign", &self.mul_assign),
            ("neg", &self.neg),
            ("not", &self.not),
            ("partial_eq", &self.partial_eq),
            ("partial_ord", &self.partial_ord),
            ("meta_sized", &self.meta_sized),
            ("pointee_sized", &self.pointee_sized),
            ("range_bounds", &self.range_bounds),
            ("rem", &self.rem),
            ("rem_assign", &self.rem_assign),
            ("shl", &self.shl),
            ("shl_assign", &self.shl_assign),
            ("shr", &self.shr),
            ("shr_assign", &self.shr_assign),
            ("sized", &self.sized),
            ("sub", &self.sub),
            ("sub_assign", &self.sub_assign),
            ("tuple", &self.tuple),
            ("try_", &self.try_),
            ("from_residual", &self.from_residual),
        ]
    }
}

/// How a binary operator hands its operands to the trait method it dispatches to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperandMode {
    /// `a + b` -> `Add::add(a, b)` -- both operands by value.
    ByValue,
    /// `a == b` -> `PartialEq::eq(&a, &b)` -- both operands by shared reference.
    ByRef,
    /// `a += b` -> `AddAssign::add_assign(&mut a, b)` -- the place by `&mut`, the operand by value.
    AssignInPlace,
}

/// Trait and method a binary operator dispatches to, and how its operands are passed.
pub fn binary_op_to_trait(
    op: &syn::BinOp,
    error_level: ErrorLevel,
) -> Result<(&'static TraitPath, &'static str, OperandMode)> {
    use OperandMode::{AssignInPlace, ByRef, ByValue};

    let traits = &WELL_KNOWN_TRAITS;
    let (trait_path, method_name, operand_mode) = match op {
        BinOp::Add(_) => (&traits.add, "add", ByValue),
        BinOp::Sub(_) => (&traits.sub, "sub", ByValue),
        BinOp::Mul(_) => (&traits.mul, "mul", ByValue),
        BinOp::Div(_) => (&traits.div, "div", ByValue),
        BinOp::Rem(_) => (&traits.rem, "rem", ByValue),
        BinOp::BitXor(_) => (&traits.bit_xor, "bitxor", ByValue),
        BinOp::BitAnd(_) => (&traits.bit_and, "bitand", ByValue),
        BinOp::BitOr(_) => (&traits.bit_or, "bitor", ByValue),
        BinOp::Shl(_) => (&traits.shl, "shl", ByValue),
        BinOp::Shr(_) => (&traits.shr, "shr", ByValue),
        BinOp::Eq(_) => (&traits.partial_eq, "eq", ByRef),
        BinOp::Ne(_) => (&traits.partial_eq, "ne", ByRef),
        BinOp::Lt(_) => (&traits.partial_ord, "lt", ByRef),
        BinOp::Le(_) => (&traits.partial_ord, "le", ByRef),
        BinOp::Ge(_) => (&traits.partial_ord, "ge", ByRef),
        BinOp::Gt(_) => (&traits.partial_ord, "gt", ByRef),
        BinOp::AddAssign(_) => (&traits.add_assign, "add_assign", AssignInPlace),
        BinOp::SubAssign(_) => (&traits.sub_assign, "sub_assign", AssignInPlace),
        BinOp::MulAssign(_) => (&traits.mul_assign, "mul_assign", AssignInPlace),
        BinOp::DivAssign(_) => (&traits.div_assign, "div_assign", AssignInPlace),
        BinOp::RemAssign(_) => (&traits.rem_assign, "rem_assign", AssignInPlace),
        BinOp::BitXorAssign(_) => (&traits.bit_xor_assign, "bitxor_assign", AssignInPlace),
        BinOp::BitAndAssign(_) => (&traits.bit_and_assign, "bitand_assign", AssignInPlace),
        BinOp::BitOrAssign(_) => (&traits.bit_or_assign, "bitor_assign", AssignInPlace),
        BinOp::ShlAssign(_) => (&traits.shl_assign, "shl_assign", AssignInPlace),
        BinOp::ShrAssign(_) => (&traits.shr_assign, "shr_assign", AssignInPlace),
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

    Ok((trait_path, method_name, operand_mode))
}

/// Whether `op` is a compound assignment (`+=`, `<<=`, ...), which writes through its
/// left operand instead of producing a value.
pub fn is_compound_assign(op: &syn::BinOp) -> bool {
    matches!(
        binary_op_to_trait(op, ErrorLevel::Minimal),
        Ok((_, _, OperandMode::AssignInPlace))
    )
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
