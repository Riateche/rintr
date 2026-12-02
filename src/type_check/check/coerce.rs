use {
    crate::{
        Error, Result,
        infer::VarOrigin,
        type_::{RefType, Type},
        type_check::{
            check::{context::Checker, expectation::Expectation},
            expression::{
                Expression, ExpressionKind, coerce_pointer, coerce_unsize_to_dyn,
                fn_pointer_to_unsafe, mutable_reborrow, reference_to_pointer, shared_reborrow,
                unsize_array_reference,
            },
        },
    },
    proc_macro2::Span,
    std::mem,
};

/// Where a coercion happens, for the one way in which the places differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoercionSite {
    /// An argument of a call. A `&mut T` passed where a `&mut T` is expected is
    /// reborrowed, so that the caller keeps its reference.
    Argument,
    /// Any other place where a coercion applies.
    Other,
}

/// The common type of several expressions that produce the value of one construct: the
/// branches of an `if`, the arms of a `match`, the items of an array, the `break`s of a
/// loop.
///
/// Each expression is coerced to the type of the construct as it is added. That type is
/// the expected one when the surroundings say what it is, and otherwise whatever the
/// first expression that produces a value has.
#[derive(Debug)]
pub struct CoerceMany {
    target: Type,
    /// How many expressions were added.
    pushed: usize,
    /// Whether every expression added so far has the type `!`.
    all_never: bool,
}

impl CoerceMany {
    /// The type the expressions are coerced to.
    pub fn target(&self) -> &Type {
        &self.target
    }
}

impl Checker<'_> {
    /// Make the expression `expr` of type `found` usable where `target` is needed, at one
    /// of the places where the language allows a coercion.
    ///
    /// In order: `!` becomes anything; types that can be made the same are; a `&mut T`
    /// becomes a `&T`; a reference is dereferenced or unsized until it fits; a reference or
    /// a pointer becomes a raw pointer; a safe function becomes an `unsafe fn` pointer.
    /// A coercion that changes the value wraps `expr` in
    /// the node that performs it. An error means that no coercion applies.
    pub fn coerce(
        &mut self,
        expr: &mut Expression,
        found: &Type,
        target: &Type,
        site: CoercionSite,
    ) -> Result<()> {
        let span = expr.span.clone();
        let found_now = self.resolve_if_possible(found)?;
        let target_now = self.resolve_if_possible(target)?;

        if found_now.is_never() {
            // Whatever is expected is never produced. A type that is not known yet may
            // have no other reason to be anything, which the variable it is unified with
            // here records.
            if target_now.is_unknown() {
                let diverging = self
                    .table
                    .fresh_type(VarOrigin::Diverging { span: span.clone() });
                self.unify(&target_now, &diverging, &span)?;
            }
            return Ok(());
        }
        if found_now.is_unknown() || target_now.is_unknown() {
            return self.unify(target, found, &span);
        }

        match (&found_now, &target_now) {
            (Type::Ref(found_ref), Type::Ref(target_ref)) => {
                self.coerce_reference(expr, found_ref, target_ref, &found_now, &target_now, site)
            }
            (Type::Ref(_) | Type::Pointer(_), Type::Pointer(target_pointer)) => {
                if self.try_unify(&target_now, &found_now) {
                    return Ok(());
                }
                // A reference becomes a pointer to the same thing, which settles a pointee
                // that is still being inferred on either side.
                if let Type::Ref(found_ref) = &found_now
                    && (found_ref.is_mutable() || !target_pointer.is_mutable())
                    && self.try_unify(target_pointer.target(), found_ref.target())
                {
                    expr.type_ = self.table.resolve(&found_now);
                    *expr = reference_to_pointer(expr, self.table.resolve(&target_now));
                    return Ok(());
                }
                let found_full = self.table.resolve(&found_now);
                let target_full = self.table.resolve(&target_now);
                expr.type_ = found_full.clone();
                if let Some(coerced) = coerce_pointer(expr, &target_full)? {
                    let coerced_type = coerced.type_.clone();
                    *expr = coerced;
                    // The cast keeps a pointee that is still being inferred as it is, so
                    // this is what settles it.
                    return self.unify(&target_full, &coerced_type, &span);
                }
                if !found_full.has_inference_variables() && !target_full.has_inference_variables() {
                    let coerced = coerce_unsize_to_dyn(&mut self.analysis(), expr, &target_full)?;
                    if let Some(coerced) = coerced {
                        *expr = coerced;
                        return Ok(());
                    }
                }
                Err(self.mismatch_with_notes(&target_full, &found_full, &span))
            }
            (Type::Fn(found_fn), Type::Fn(target_fn)) => {
                // A safe function is usable where an `unsafe fn` of the same signature is
                // expected. Nothing goes the other way.
                if target_fn.is_unsafe() && !found_fn.is_unsafe() {
                    let found_as_unsafe: Type = found_fn.clone().with_unsafe(true).into();
                    if !self.try_unify(&target_now, &found_as_unsafe) {
                        return Err(self.mismatch(&target_now, &found_now, &span));
                    }
                    expr.type_ = self.table.resolve(&found_now);
                    *expr = fn_pointer_to_unsafe(expr, self.table.resolve(&target_now));
                    return Ok(());
                }
                self.unify(&target_now, &found_now, &span)
            }
            _ => self.unify(&target_now, &found_now, &span),
        }
    }

    fn coerce_reference(
        &mut self,
        expr: &mut Expression,
        found_ref: &RefType,
        target_ref: &RefType,
        found: &Type,
        target: &Type,
        site: CoercionSite,
    ) -> Result<()> {
        let span = expr.span.clone();
        // A shared reference never yields a mutable one.
        if target_ref.is_mutable() && !found_ref.is_mutable() {
            return Err(self.mismatch(target, found, &span));
        }
        let weakens = found_ref.is_mutable() && !target_ref.is_mutable();
        // What is referred to, or a part of it, may need to be resolved using a pending
        // obligation (e.g. the item of an iterator).
        // Unifying first would make it whatever is asked for here, a trait
        // object included, where it is a type that only coerces to that.
        // And no coercion is tried for a type that is not fully known.
        if self
            .table
            .resolve(found_ref.target())
            .has_inference_variables()
        {
            self.process_obligations()?;
        }
        if self.try_unify(target_ref.target(), found_ref.target()) {
            if weakens {
                *expr = shared_reborrow(expr, found_ref);
            } else if found_ref.is_mutable()
                && site == CoercionSite::Argument
                && !matches!(expr.kind, ExpressionKind::Reference(_))
            {
                // A borrow that was only just taken has nothing to leave behind, so it is
                // passed on as it is.
                *expr = mutable_reborrow(expr, found_ref);
            }
            return Ok(());
        }

        let found_target = self.table.resolve(found_ref.target());
        let target_target = self.table.resolve(target_ref.target());
        if let (Type::Array(array), Type::Slice(slice)) = (&found_target, &target_target) {
            self.unify(slice.item(), array.item(), &span)?;
            *expr = unsize_array_reference(
                expr,
                &found_target,
                target_target.clone(),
                target_ref.is_mutable(),
            );
            return Ok(());
        }

        let found_full = self.table.resolve(found);
        let target_full = self.table.resolve(target);
        expr.type_ = found_full.clone();
        if self.coerce_through_deref(expr, found_ref, target_ref)? {
            return Ok(());
        }
        if !found_full.has_inference_variables() && !target_full.has_inference_variables() {
            let coerced = coerce_unsize_to_dyn(&mut self.analysis(), expr, &target_full)?;
            if let Some(coerced) = coerced {
                *expr = coerced;
                return Ok(());
            }
        }
        Err(self.mismatch_with_notes(&target_full, &found_full, &span))
    }

    /// [`Self::mismatch`], with what was noted about why no
    /// coercion applies: the trait a type would have to implement to become a trait object.
    fn mismatch_with_notes(&mut self, expected: &Type, found: &Type, span: &Span) -> Error {
        let notes = mem::take(&mut self.analysis.details);
        self.mismatch(expected, found, span).with_details(&notes)
    }

    /// Start collecting the expressions that produce the value of the construct at
    /// `span`.
    pub fn coerce_many(&mut self, expected: &Expectation, span: &Span) -> CoerceMany {
        let target = match expected.only_has_type(&self.table) {
            Some(type_) => type_,
            None => self.fresh_type(span),
        };
        CoerceMany {
            target,
            pushed: 0,
            all_never: true,
        }
    }

    /// Add `expr`, of type `found`, to the expressions that produce the value.
    pub fn coerce_many_push(
        &mut self,
        coercion: &mut CoerceMany,
        expr: &mut Expression,
        found: &Type,
    ) -> Result<()> {
        coercion.pushed += 1;
        if !self.table.shallow_resolve(found).is_never() {
            coercion.all_never = false;
        }
        self.coerce(expr, found, &coercion.target, CoercionSite::Other)
    }

    /// Add a value of type `found` that was already coerced to the type of the construct
    /// where it is produced: a block coerces its own tail expression. `span` is where to
    /// report it.
    pub fn coerce_many_push_coerced(
        &mut self,
        coercion: &mut CoerceMany,
        found: &Type,
        span: &Span,
    ) -> Result<()> {
        coercion.pushed += 1;
        if self.table.shallow_resolve(found).is_never() {
            return Ok(());
        }
        coercion.all_never = false;
        self.unify(&coercion.target, found, span)
    }

    /// Add a `()` that no expression produces: a block that ends without a tail
    /// expression, a `break` with no value. `span` is where to report it.
    pub fn coerce_many_push_unit(&mut self, coercion: &mut CoerceMany, span: &Span) -> Result<()> {
        coercion.pushed += 1;
        coercion.all_never = false;
        self.unify(&coercion.target, &Type::UNIT, span)
    }

    /// The type of the construct. It is `!` when nothing produces its value.
    pub fn coerce_many_finish(&mut self, coercion: CoerceMany) -> Type {
        if coercion.pushed == 0 || coercion.all_never {
            return Type::Never;
        }
        coercion.target
    }
}
