use {
    crate::{
        bail,
        definitions::TraitPath,
        error::{Error, ErrorId, ErrorLevel, Result, unsupported},
        well_known::WELL_KNOWN,
    },
    syn::BinOp,
};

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

    let traits = &WELL_KNOWN.traits;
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
    let traits = &WELL_KNOWN.traits;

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
