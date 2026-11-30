//! Dereferencing through `Deref` and `DerefMut` implementations.
//!
//! One `*` in the source becomes two nodes here: the call to `deref`, and a real
//! reference dereference of the `&Target` it returned. That second one is the only
//! kind anything downstream ever sees -- lowering turns it into a
//! [`Projection::Deref`](crate::execution::Projection), and execution follows an
//! address, exactly as it does for a `&T` the user wrote themselves.

use {
    crate::{
        definitions::{MethodDefinition, TraitInstance},
        error::{Context, ErrorLevel, Result},
        packages::TraitRequest,
        type_::{PointerType, RefType, Type, UnresolvedAssociatedType},
        type_check::{
            context::AnalysisContext,
            expression::{
                Expression, ExpressionKind,
                call::CallExpression,
                cast::{CastAction, CastExpression, unsize_to_dyn},
                unary::UnaryExpression,
                unsize::UnsizeExpression,
            },
        },
        well_known::WELL_KNOWN,
    },
    proc_macro2::Span,
    syn::Ident,
};

/// How far a value may be dereferenced while looking for something on it.
///
/// It guards against a cyclic `impl Deref for A { type Target = A; }`.
pub const MAX_AUTODEREF_STEPS: usize = 16;

/// How one `*` step (or unsize) is performed.
#[derive(Debug, Clone, PartialEq)]
pub enum DerefKind {
    /// `&T`, `&mut T` or `*const T`: the machine dereference, no trait involved.
    Builtin,
    /// `Box<T>`: also built in, follows the pointer it holds.
    Box,
    /// A `Deref`/`DerefMut` impl, or a `T: Deref` bound in a generic body.
    Trait {
        method: MethodDefinition,
        mutable: bool,
    },
    /// `[T; N]` seen as `[T]`. Rust calls this an unsizing coercion and has no `Deref` for
    /// it, but it sits in the same position every search through a type does, so it is
    /// carried here rather than in a walker of its own.
    Unsize,
}

/// Why a dereference or unsize is being looked up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DerefPurpose {
    /// A `*` the user wrote. Only real dereferences count.
    /// Unsize coercion is not allowed, so `*arr` stays an error.
    Explicit,
    /// Method probing, coercion, field and index lookup.
    /// Both dereference and unsize coercions are allowed.
    Auto,
}

/// One dereference step: how to take it, and what it yields.
#[derive(Debug, Clone, PartialEq)]
pub struct DerefStep {
    pub kind: DerefKind,
    /// Type of `*expr` after this step.
    pub target: Type,
}

/// The answer to "how is this type dereferenced?".
///
/// Only [`Self::Step`] is actionable; the rest are reasons there is nothing to do, kept
/// apart because callers react to them differently. A missing impl is an error where the
/// user wrote `*`, but merely the end of the chain when method resolution is walking it.
#[derive(Debug, Clone, PartialEq)]
pub enum TypeDerefInfo {
    /// The type still has inference variables; ask again on a later iteration.
    Unknown,
    /// No `Deref` impl. Whether that is an error is the caller's decision.
    NoDeref,
    /// `Deref` is implemented but `DerefMut` is not, and a mutable step was asked for.
    NoDerefMut,
    Step(DerefStep),
}

/// `Deref` or `DerefMut` with no arguments -- neither takes any besides `Self`.
fn deref_trait(context: &AnalysisContext<'_>, mutable: bool) -> Result<TraitInstance> {
    let path = if mutable {
        &WELL_KNOWN.traits.deref_mut
    } else {
        &WELL_KNOWN.traits.deref
    };
    Ok(TraitInstance::new(
        context.definitions.item_graph.trait_item(path)?.clone(),
        Vec::new(),
    ))
}

fn method_ident(mutable: bool, span: &Span) -> Ident {
    Ident::new(if mutable { "deref_mut" } else { "deref" }, span.clone())
}

/// One dereference step for `type_`. `mutable` selects `DerefMut` over `Deref`.
pub fn deref_lookup(
    context: &mut AnalysisContext<'_>,
    type_: &Type,
    mutable: bool,
    purpose: DerefPurpose,
    span: &Span,
) -> Result<TypeDerefInfo> {
    // Built-in references never consult an impl. `core` does contain
    // `impl<T: ?Sized> Deref for &T`, but its body (`fn deref(&self) -> &T { self }`) is
    // only well-typed under deref coercion, so dispatching there would not terminate.
    // Mutability is not checked here because nothing in the interpreter checks it yet:
    // `*r = v` through a `&T` is already accepted.
    let builtin_target = match type_ {
        Type::Ref(type_) => Some(type_.target().clone()),
        Type::Pointer(type_) => Some(type_.target().clone()),
        _ => None,
    };
    if let Some(target) = builtin_target {
        return Ok(TypeDerefInfo::Step(DerefStep {
            kind: DerefKind::Builtin,
            target,
        }));
    }
    if let Some(target) = type_.box_target() {
        return Ok(TypeDerefInfo::Step(DerefStep {
            kind: DerefKind::Box,
            target: target.clone(),
        }));
    }

    if purpose == DerefPurpose::Auto
        && let Type::Array(array) = type_
    {
        return Ok(TypeDerefInfo::Step(DerefStep {
            kind: DerefKind::Unsize,
            target: Type::new_slice(array.item().clone()),
        }));
    }

    // Binding the call to whatever impl happens to match a half-inferred type would
    // commit to it; wait for the type instead.
    if type_.has_inference_variables() {
        return Ok(TypeDerefInfo::Unknown);
    }

    let error_level = context.error_level;
    let deref = deref_trait(context, false)?;
    let wanted = if mutable {
        deref_trait(context, true)?
    } else {
        deref.clone()
    };

    // A `T: Deref` bound proves the impl exists without there being one to look at: the
    // method comes from the trait declaration, and `Target` stays associated until the
    // body is instantiated.
    let bounds = context.knowns.trait_impls(type_);
    if bounds.contains(&deref) {
        if !bounds.contains(&wanted) {
            return Ok(TypeDerefInfo::NoDerefMut);
        }
        let method = wanted
            .definition(context.definitions, context.knowns, error_level)?
            .item(&method_ident(mutable, span))?
            .as_method()
            .context(error_level, "trait item is not a method")?
            .clone();
        return Ok(TypeDerefInfo::Step(DerefStep {
            kind: DerefKind::Trait { method, mutable },
            target: UnresolvedAssociatedType::new(
                type_.clone(),
                deref,
                Ident::new("Target", span.clone()),
            )
            .into(),
        }));
    }

    // Not being derefable is an ordinary outcome here, not a failure worth a message.
    let Ok(deref_impl) = context.definitions.trait_impl(
        type_,
        TraitRequest::Instance(&deref),
        context.knowns,
        ErrorLevel::Minimal,
    ) else {
        return Ok(TypeDerefInfo::NoDeref);
    };
    // `Target` is declared on `Deref`, so it is read from the `Deref` impl even when the
    // step itself goes through `DerefMut`.
    let target = deref_impl
        .item(&Ident::new("Target", span.clone()))?
        .as_type()
        .context(error_level, "`Deref::Target` is not an associated type")?
        .type_()
        .context(error_level, "missing `Target` type in `Deref` impl")?
        .clone();

    let wanted_impl = if mutable {
        let Ok(impl_) = context.definitions.trait_impl(
            type_,
            TraitRequest::Instance(&wanted),
            context.knowns,
            ErrorLevel::Minimal,
        ) else {
            return Ok(TypeDerefInfo::NoDerefMut);
        };
        impl_
    } else {
        deref_impl
    };
    // Missing method here is an internal error because we validate the impl before
    // adding it to `package.trait_impls`.
    let method = wanted_impl.method(&method_ident(mutable, span))?.clone();

    Ok(TypeDerefInfo::Step(DerefStep {
        kind: DerefKind::Trait { method, mutable },
        target,
    }))
}

/// Construct an expression representing a dereferencing step.
///
/// For a built-in reference it returns `*base`. For a trait step it is
/// `*Deref::deref(&base)`: the call, and then a dereference of what
/// it returned.
pub fn deref_step_to_expression(
    context: &mut AnalysisContext<'_>,
    base: Expression,
    step: &DerefStep,
    is_mutable_place: bool,
    span: &Span,
) -> Result<Expression> {
    // An array seen as a slice is the same place, so there is no `*` to append -- the node
    // only changes what the place is called.
    if let DerefKind::Unsize = step.kind {
        let mut base = base;
        if is_mutable_place {
            base.mark_mutable_place();
        }
        return Ok(Expression {
            type_: step.target.clone(),
            span: base.span.clone(),
            kind: ExpressionKind::Unsize(UnsizeExpression {
                base: Box::new(base),
            }),
        });
    }
    let base = match &step.kind {
        DerefKind::Builtin | DerefKind::Box => base,
        DerefKind::Unsize => unreachable!("handled above"),
        DerefKind::Trait { method, mutable } => {
            let call = CallExpression::from_method(
                method,
                vec![Expression::new_reference(base, *mutable)],
                span,
                span,
                span,
                false,
                None,
                context,
            )?;
            Expression {
                // Taken from the step rather than from the method's return type: under a
                // `T: Deref` bound the declaration returns `&Self::Target`, and `Self` is
                // not this type until the body is instantiated.
                type_: RefType::new(step.target.clone(), *mutable).into(),
                span: span.clone(),
                kind: call.into(),
            }
        }
    };
    Ok(Expression {
        type_: step.target.clone(),
        span: base.span.clone(),
        kind: ExpressionKind::Unary(UnaryExpression {
            base: Box::new(base),
            is_mutable_place,
            // A compiler-inserted deref: the `*` is not in the source, so it takes the span
            // of the expression it was inserted around.
            op: syn::UnOp::Deref(syn::Token![*](span.clone())),
            span: span.clone(),
        }),
    })
}

pub fn deref_steps_to_expression(
    context: &mut AnalysisContext<'_>,
    mut base: Expression,
    steps: &[DerefStep],
    is_mutable_place: bool,
    span: &Span,
) -> Result<Expression> {
    for step in steps {
        base = deref_step_to_expression(context, base.clone(), step, is_mutable_place, span)?;
    }
    Ok(base)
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
    Expression::new_reference(deref, true)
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

/// Coerce `&S` to `&dyn Tr`, and the `&mut`, `*const` and `*mut` variants.
///
/// Rust calls this an unsizing coercion, like `&[T; N]` to `&[T]` -- but that one is carried
/// as a [`DerefKind::Unsize`] step, because every search that looks *through* a type wants it
/// where a `Deref` step would be. Nothing looks through a trait object, so this one is only
/// ever applied at a coercion site, and it is a cast rather than a place: the vtable pointer
/// has to be written somewhere.
pub fn coerce_unsize_to_dyn(
    context: &mut AnalysisContext<'_>,
    base: &Expression,
    expected: &Type,
) -> Result<Option<Expression>> {
    // Both sides have to be settled. Rewriting against a type still being inferred would
    // commit to a cast a later iteration could contradict, and there would be no way back:
    // the operand has already been replaced.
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

/// Coerce `provided` from `&A` to `&B`, where `A` dereferences to `B`, or from `&mut A`
/// to `&B`.
///
/// Returns the rewritten expression, or `None` when coercion to expected type is not possible.
///
/// For example, if trait-based deref is inferred, `coerce_deref` returns
/// `Deref::deref(provided)` (or `DerefMut` if target reference is mutable).
/// If coercion from `&&T` to `&T` is needed, it returns `*provided`.
/// It can also apply multiple coercions in sequence.
///
/// A `&mut` reaching a `&` is first reborrowed as shared, `&*provided`, and any deref steps
/// start from there: `&mut T` -> `&T` is that reborrow alone, and `&mut Vec<T>` -> `&[T]`
/// hands `Deref::deref` the shared reference it takes.
pub fn coerce_deref(
    context: &mut AnalysisContext<'_>,
    provided: &Expression,
    expected: &Type,
) -> Result<Option<Expression>> {
    if provided.type_ == *expected {
        return Ok(None);
    }
    let (Type::Ref(provided_ref), Type::Ref(expected_ref)) = (&provided.type_, expected) else {
        return Ok(None);
    };
    // A shared reference never yields a mutable one.
    if expected_ref.is_mutable() && !provided_ref.is_mutable() {
        return Ok(None);
    }
    let weakens = provided_ref.is_mutable() && !expected_ref.is_mutable();
    // Both sides have to be settled. Coercing against a type still being inferred would
    // commit to a rewrite that a later iteration could contradict, and there would be no
    // way back: the argument has already been replaced.
    //
    // The shared reborrow is the exception: whatever the pointees turn out to be, a `&mut`
    // reaching a `&` goes through it first, so it can never be contradicted. It is still
    // held back while the site waits for the types to settle -- the caller equalizes right
    // after a coercion, which would pin the pointees together before a deref could be
    // found -- unless the pointee is a literal still choosing its type, which never derefs:
    // waiting would only let it fall back to `i32` first, and `f(&mut 1)` for
    // `fn f(_: &u32)` needs the `u32`. `f(r)` for `fn f<T>(_: &T)` needs the reborrow too.
    // Any deref still to come is found from the `&` it leaves, on a later round.
    if provided.type_.has_inference_variables() || expected.has_inference_variables() {
        let literal_pointee = matches!(
            provided_ref.target(),
            Type::Numeric(numeric) if numeric.is_unknown()
        );
        if weakens && (literal_pointee || !context.may_still_coerce(expected, &provided.type_)) {
            return Ok(Some(shared_reborrow(provided, provided_ref)));
        }
        return Ok(None);
    }
    let mutable = expected_ref.is_mutable();

    let span = provided.span.clone();
    let mut steps = Vec::new();
    let mut current_type = provided_ref.target().clone();
    while current_type != *expected_ref.target() {
        if steps.len() >= MAX_AUTODEREF_STEPS {
            return Ok(None);
        }
        let TypeDerefInfo::Step(step) =
            deref_lookup(context, &current_type, mutable, DerefPurpose::Auto, &span)?
        else {
            return Ok(None);
        };
        current_type = step.target.clone();
        steps.push(step);
    }
    if steps.is_empty() {
        // The pointees already agree, so the two types differ only in mutability.
        return Ok(weakens.then(|| shared_reborrow(provided, provided_ref)));
    }

    let mut expression = if weakens {
        shared_reborrow(provided, provided_ref)
    } else {
        provided.clone()
    };
    for step in &steps {
        // Every step keeps the value behind a reference, so the type gained is `&Target`
        // rather than the `Target` a `*` would produce.
        let type_ = RefType::new(step.target.clone(), mutable).into();
        // Every node this inserts is attributed to the expression being coerced: none of
        // it is written in the source.
        let span = expression.span.clone();
        expression = match &step.kind {
            // `&&T` -> `&T`: plain dereference.
            DerefKind::Builtin => {
                let Type::Ref(outer) = &expression.type_ else {
                    return Ok(None);
                };
                // The reference found behind the outer one, as it is: `&mut T` for
                // `&&mut T`, which a shared result reads through a reborrow.
                let inner = outer.target().clone();
                let deref = Expression {
                    type_: inner.clone(),
                    span: span.clone(),
                    kind: ExpressionKind::Unary(UnaryExpression {
                        base: Box::new(expression),
                        is_mutable_place: mutable,
                        op: syn::UnOp::Deref(syn::Token![*](span.clone())),
                        span: span.clone(),
                    }),
                };
                match &inner {
                    Type::Ref(inner_ref) if inner_ref.is_mutable() && !mutable => {
                        shared_reborrow(&deref, inner_ref)
                    }
                    _ => Expression { type_, ..deref },
                }
            }
            // `&Box<T>` -> `&T`: `&**expression`, through the reference and then the box.
            DerefKind::Box => {
                let Type::Ref(outer) = &expression.type_ else {
                    return Ok(None);
                };
                let box_ = Expression {
                    type_: outer.target().clone(),
                    span: span.clone(),
                    kind: ExpressionKind::Unary(UnaryExpression {
                        base: Box::new(expression),
                        is_mutable_place: mutable,
                        op: syn::UnOp::Deref(syn::Token![*](span.clone())),
                        span: span.clone(),
                    }),
                };
                let target = Expression {
                    type_: step.target.clone(),
                    span: span.clone(),
                    kind: ExpressionKind::Unary(UnaryExpression {
                        base: Box::new(box_),
                        is_mutable_place: mutable,
                        op: syn::UnOp::Deref(syn::Token![*](span.clone())),
                        span: span.clone(),
                    }),
                };
                Expression::new_reference(target, mutable)
            }
            DerefKind::Trait { method, .. } => {
                let call = CallExpression::from_method(
                    method,
                    vec![expression],
                    &span,
                    &span,
                    &span,
                    false,
                    None,
                    context,
                )?;
                Expression {
                    type_,
                    span: span.clone(),
                    kind: call.into(),
                }
            }
            // `&[T; N]` -> `&[T]`. The deref reaches the array place, the unsize renames it
            // to a slice, and the `&` is what writes the length into the new reference.
            DerefKind::Unsize => {
                let Type::Ref(reference) = &expression.type_ else {
                    return Ok(None);
                };
                let array_type = reference.target().clone();
                let deref = Expression {
                    type_: array_type,
                    span: span.clone(),
                    kind: ExpressionKind::Unary(UnaryExpression {
                        base: Box::new(expression),
                        is_mutable_place: mutable,
                        op: syn::UnOp::Deref(syn::Token![*](span.clone())),
                        span: span.clone(),
                    }),
                };
                let unsized_ = Expression {
                    type_: step.target.clone(),
                    span: span.clone(),
                    kind: ExpressionKind::Unsize(UnsizeExpression {
                        base: Box::new(deref),
                    }),
                };
                Expression::new_reference(unsized_, mutable)
            }
        };
    }
    Ok(Some(expression))
}
