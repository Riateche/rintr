//! The nodes of the adjustments the checker makes to an expression: dereferences that
//! are not written in the source, reborrows, and coercions of references and pointers.

use {
    crate::{
        error::{ErrorLevel, Result},
        type_::{PointerType, RefType, Type},
        type_check::{
            context::AnalysisContext,
            expression::{
                Expression, ExpressionKind,
                cast::{CastAction, CastExpression, unsize_to_dyn},
                unary::UnaryExpression,
                unsize::UnsizeExpression,
            },
        },
    },
    proc_macro2::Span,
};

/// How far a value may be dereferenced while looking for something on it.
///
/// It guards against a cyclic `impl Deref for A { type Target = A; }`.
pub const MAX_AUTODEREF_STEPS: usize = 16;

/// `*base`, a place of the type `target`, for a dereference that is not written in the
/// source. One that goes through `Deref` rather than through a reference is bound to
/// the trait's method when the body has been checked.
pub fn deref_place(
    base: Expression,
    target: Type,
    is_mutable_place: bool,
    span: &Span,
) -> Expression {
    Expression {
        type_: target,
        span: base.span.clone(),
        kind: ExpressionKind::Unary(UnaryExpression {
            base: Box::new(base),
            is_mutable_place,
            // The `*` takes the span of the expression it was inserted around.
            op: syn::UnOp::Deref(syn::Token![*](span.clone())),
            span: span.clone(),
        }),
    }
}

/// The array `base` seen as the slice `target`. Rust calls this an unsizing coercion and
/// has no `Deref` for it, but it sits in the same position every search through a type
/// does. It is the same place, so there is no `*`: the node only changes what the place
/// is called.
pub fn unsize_place(mut base: Expression, target: Type, is_mutable_place: bool) -> Expression {
    if is_mutable_place {
        base.mark_mutable_place();
    }
    Expression {
        type_: target,
        span: base.span.clone(),
        kind: ExpressionKind::Unsize(UnsizeExpression {
            base: Box::new(base),
        }),
    }
}

/// `x` -> `&mut *x`: the reborrow Rust inserts where a `&mut T` is passed on as a `&mut T`.
///
/// Without it, handing on a `&mut` that was read out of a place would move it, and moving a
/// field out of a value that implements `Drop` is rejected -- while in Rust
/// `f(guard.field)` leaves `guard` whole, because what it passes is a fresh borrow of the
/// referent rather than the reference itself. `rustc` records the same adjustment, and it is
/// also how `guard.field.method()` reaches a method of the referent.
///
/// A borrow that was only just taken is skipped: it has nothing to leave behind, and
/// rewriting it would put `&mut *&mut x` in every lowered body.
pub fn coerce_reborrow(provided: &Expression) -> Option<Expression> {
    if matches!(provided.kind, ExpressionKind::Reference(_)) {
        return None;
    }
    let Type::Ref(reference) = &provided.type_ else {
        return None;
    };
    // Coercing against a type still being inferred would commit to a rewrite a later
    // iteration could contradict, and the argument has already been replaced.
    if !reference.is_mutable() || provided.type_.has_inference_variables() {
        return None;
    }
    let span = provided.span.clone();
    let mut base = provided.clone();
    // The reborrow writes through the reference, so any `*` inside it wants `DerefMut`.
    base.mark_mutable_place();
    let deref = Expression {
        type_: reference.target().clone(),
        span: span.clone(),
        kind: UnaryExpression {
            base: Box::new(base),
            is_mutable_place: true,
            op: syn::UnOp::Deref(syn::Token![*](span.clone())),
            span: span.clone(),
        }
        .into(),
    };
    Some(Expression::new_reference(deref, true))
}

/// `x` -> `&mut *x`, for a `provided` whose type is the mutable reference `provided_ref`.
///
/// What [`coerce_reborrow`] builds, without its conditions: the caller has decided that the
/// reborrow is wanted, and the pointee may still mention inference variables.
///
/// This is the reborrow of an argument, which makes it a two-phase borrow: in
/// `f(r, r.len())` the arguments after it can still read through `r`.
pub fn mutable_reborrow(provided: &Expression, provided_ref: &RefType) -> Expression {
    let span = provided.span.clone();
    let mut base = provided.clone();
    // The reborrow writes through the reference, so any `*` inside it wants `DerefMut`.
    base.mark_mutable_place();
    let deref = Expression {
        type_: provided_ref.target().clone(),
        span: span.clone(),
        kind: UnaryExpression {
            base: Box::new(base),
            is_mutable_place: true,
            op: syn::UnOp::Deref(syn::Token![*](span.clone())),
            span: span.clone(),
        }
        .into(),
    };
    Expression::new_two_phase_reference(deref, true)
}

/// `r` -> `&*r` seen as a slice: a reference to the array `array` turned into a reference to
/// the slice of its items, mutable when `mutable` is set.
///
/// The deref reaches the array place, the unsize renames it to a slice, and the `&` is what
/// writes the length into the new reference.
pub fn unsize_array_reference(
    provided: &Expression,
    array: &Type,
    slice: Type,
    mutable: bool,
) -> Expression {
    let span = provided.span.clone();
    let deref = Expression {
        type_: array.clone(),
        span: span.clone(),
        kind: ExpressionKind::Unary(UnaryExpression {
            base: Box::new(provided.clone()),
            is_mutable_place: mutable,
            op: syn::UnOp::Deref(syn::Token![*](span.clone())),
            span: span.clone(),
        }),
    };
    let unsized_ = Expression {
        type_: slice,
        span,
        kind: ExpressionKind::Unsize(UnsizeExpression {
            base: Box::new(deref),
        }),
    };
    Expression::new_reference(unsized_, mutable)
}

/// `r` -> `&*r`: a `&mut T` read as a `&T`.
///
/// A fresh borrow of the referent rather than the reference itself:
/// moving `r` would leave it unusable afterwards.
pub fn shared_reborrow(provided: &Expression, provided_ref: &RefType) -> Expression {
    let span = provided.span.clone();
    let deref = Expression {
        type_: provided_ref.target().clone(),
        span: span.clone(),
        kind: UnaryExpression {
            base: Box::new(provided.clone()),
            is_mutable_place: false,
            op: syn::UnOp::Deref(syn::Token![*](span.clone())),
            span: span.clone(),
        }
        .into(),
    };
    Expression::new_reference(deref, false)
}

/// Coerce `provided` to a raw pointer:
/// * from `&T` to `*const T`
/// * from `&mut T` to `*mut T` or `*const T`
/// * from `*mut T` to `*const T`
/// * from any of the above to the matching pointer to a slice when the pointee is an array.
///
/// Returns the rewritten expression, or `None` when this is not that coercion. The rewrite
/// is the `as` cast that performs the same conversion: a reference and a raw pointer to the
/// same type have the same representation, wide or thin, as do the two mutabilities of a
/// pointer, and unsizing an array keeps the address and writes the length beside it.
pub fn coerce_pointer(base: &Expression, expected: &Type) -> Result<Option<Expression>> {
    if base.type_ == *expected {
        return Ok(None);
    }
    let Type::Pointer(expected_pointer) = expected else {
        return Ok(None);
    };
    let provided_target = match &base.type_ {
        Type::Ref(provided) => {
            if base.type_.has_inference_variables() {
                return Ok(None);
            }
            // A shared reference never yields a mutable pointer.
            if expected_pointer.is_mutable() && !provided.is_mutable() {
                return Ok(None);
            }
            provided.target().clone()
        }
        // Weakening a pointer, unsizing one, or both at once. Gaining `mut` is the only case
        // that is not allowed. Mutability alone decides that this is the
        // coercion, so unlike the cases above it can be settled while the target is still
        // an inference variable -- equalizing the rewritten expression against `expected`
        // is what resolves the target, and a `*mut _` can reach a `*const T` no other way.
        Type::Pointer(provided) if provided.is_mutable() || !expected_pointer.is_mutable() => {
            provided.target().clone()
        }
        _ => return Ok(None),
    };
    let expected_target = expected_pointer.target();
    let (target, action) = if expected_target == &provided_target
        || expected_target.has_inference_variables()
        || provided_target.has_inference_variables()
    {
        // The pointee stands as it is, and so do the bytes. A pointee still being inferred
        // is left to the equalization that follows, which can only settle on this type.
        (provided_target, CastAction::Bits)
    } else if let (Type::Array(array), Type::Slice(slice)) = (&provided_target, expected_target)
        && array.item() == slice.item()
    {
        // `&mut [T; N]` -> `*mut [T]`, or `*mut [T; N]` -> `*const [T]`: the address stands
        // and the array's length becomes the pointer's. Reaching a slice pointer takes this
        // one step, the same one `as` makes -- there is no pointer to an array in between.
        (
            expected_target.clone(),
            CastAction::Unsize(array.length().clone()),
        )
    } else {
        return Ok(None);
    };
    let expected = Type::Pointer(PointerType::new(target, expected_pointer.is_mutable()));
    // Two pointers whose pointees are still being inferred take the provided pointee
    // above, so the rewrite can land on the type it started from. Casting a value to its
    // own type is an identity the lowered body is better off without, and a coercion site
    // that keeps asking for it would wrap the expression again every round.
    if base.type_ == expected {
        return Ok(None);
    }
    Ok(Some(Expression {
        type_: expected.clone(),
        span: base.span.clone(),
        kind: ExpressionKind::Cast(CastExpression {
            base: Box::new(base.clone()),
            destination_type: expected.clone(),
            // Both sides are settled by the time the action is chosen above, so it is
            // recorded now rather than left to a `resolve` pass that a coercion made on the
            // last iteration would never get.
            action: Some(action),
            // A compiler-inserted cast: every span it carries is the expression it wraps.
            destination_type_span: base.span.clone(),
            as_span: base.span.clone(),
            span: base.span.clone(),
        }),
    }))
}

/// `base`, a reference, as the raw pointer `pointer` to what it refers to.
pub fn reference_to_pointer(base: &Expression, pointer: Type) -> Expression {
    Expression {
        type_: pointer.clone(),
        span: base.span.clone(),
        kind: ExpressionKind::Cast(CastExpression {
            base: Box::new(base.clone()),
            destination_type: pointer,
            action: Some(CastAction::Bits),
            // A compiler-inserted cast: every span it carries is the expression it wraps.
            destination_type_span: base.span.clone(),
            as_span: base.span.clone(),
            span: base.span.clone(),
        }),
    }
}

/// `base`, a safe function pointer, as the `unsafe fn` pointer type `pointer` with the same
/// signature. The address stands; only what a call through it requires changes.
pub fn fn_pointer_to_unsafe(base: &Expression, pointer: Type) -> Expression {
    Expression {
        type_: pointer.clone(),
        span: base.span.clone(),
        kind: ExpressionKind::Cast(CastExpression {
            base: Box::new(base.clone()),
            destination_type: pointer,
            action: Some(CastAction::Bits),
            // A compiler-inserted cast: every span it carries is the expression it wraps.
            destination_type_span: base.span.clone(),
            as_span: base.span.clone(),
            span: base.span.clone(),
        }),
    }
}

/// Coerce `&S` to `&dyn Tr`, and the `&mut`, `*const` and `*mut` variants.
///
/// Rust calls this an unsizing coercion, like `&[T; N]` to `&[T]` -- but that one is a
/// step of its own ([`unsize_place`]), because every search that looks *through* a type
/// wants it where a `Deref` step would be. Nothing looks through a trait object, so this one is only
/// ever applied at a coercion site, and it is a cast rather than a place: the vtable pointer
/// has to be written somewhere.
pub fn coerce_unsize_to_dyn(
    context: &mut AnalysisContext<'_>,
    base: &Expression,
    expected: &Type,
) -> Result<Option<Expression>> {
    // Both sides have to be settled: whether the trait is implemented is decided here.
    if base.type_ == *expected
        || base.type_.has_inference_variables()
        || expected.has_inference_variables()
    {
        return Ok(None);
    }
    let Some(Type::Dyn(target)) = expected.pointee() else {
        return Ok(None);
    };
    // Mutability may be weakened on the way but never gained, and a reference may become a
    // pointer but not the other way round.
    let source_target = match (&base.type_, expected) {
        (Type::Ref(source), Type::Ref(expected)) => {
            (source.is_mutable() || !expected.is_mutable()).then(|| source.target())
        }
        (Type::Ref(source), Type::Pointer(expected)) => {
            (source.is_mutable() || !expected.is_mutable()).then(|| source.target())
        }
        (Type::Pointer(source), Type::Pointer(expected)) => {
            (source.is_mutable() || !expected.is_mutable()).then(|| source.target())
        }
        _ => None,
    };
    let Some(source_target) = source_target else {
        return Ok(None);
    };
    // A coercion site offers a conversion rather than demanding one, so a source that cannot
    // reach the trait object is not an error here. Its
    // reason is kept as a detail, which is what makes that mismatch say `the trait bound
    // `S: Tr` is not satisfied` rather than only naming the two types.
    let action = match unsize_to_dyn(
        &base.type_,
        source_target,
        expected,
        target,
        context,
        &base.span,
    ) {
        Ok(action) => action,
        Err(error) => {
            if context.error_level != ErrorLevel::Minimal {
                // Only the explanatory details. The one that points at a span points at this
                // very expression, where no bound was written, and the mismatch already
                // reports that location.
                for detail in error.details().iter().filter(|d| d.span().is_none()) {
                    if !context
                        .details
                        .iter()
                        .any(|existing| existing.message() == detail.message())
                    {
                        context.details.push(detail.clone());
                    }
                }
            }
            return Ok(None);
        }
    };
    Ok(Some(Expression {
        type_: expected.clone(),
        span: base.span.clone(),
        kind: ExpressionKind::Cast(CastExpression {
            base: Box::new(base.clone()),
            destination_type: expected.clone(),
            // Both sides are settled by the time the action is chosen above, so it is
            // recorded now rather than left to a `resolve` pass that a coercion made on the
            // last iteration would never get.
            action: Some(action),
            // A compiler-inserted cast: every span it carries is the expression it wraps.
            destination_type_span: base.span.clone(),
            as_span: base.span.clone(),
            span: base.span.clone(),
        }),
    }))
}
