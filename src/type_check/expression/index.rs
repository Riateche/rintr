//! Indexing through `Index` and `IndexMut` implementations.
//!
//! `a[i]` is sugar for `*Index::index(&a, i)`, or `*IndexMut::index_mut(&mut a, i)` where
//! the result is written through. As with `Deref`, one pair of brackets becomes two nodes:
//! the call, and a real reference dereference of the `&Output` it returned. That second one
//! is what downstream sees -- lowering turns it into a
//! [`Projection::Deref`](crate::execution::Projection), so `a[i]` is a place that can be
//! read, assigned, and handed out by reference, with no indexing support needed below
//! analysis.

use {
    crate::{
        bail,
        definitions::{
            MethodDefinition, ParamMapping, ParameterValue, SubstitutionContext, TraitInstance,
        },
        error::{Context, Error, ErrorId, ErrorLevel, Result, ResultCollector},
        packages::TraitRequest,
        scoped,
        type_::{RefType, Type, UnresolvedAssociatedType},
        type_check::{
            context::AnalysisContext,
            expression::{
                Expression, ExpressionKind,
                call::CallExpression,
                deref::{
                    DerefPurpose, DerefStep, MAX_AUTODEREF_STEPS, TypeDerefInfo, deref_lookup,
                    deref_steps_to_expression,
                },
                unary::UnaryExpression,
            },
        },
        well_known::WELL_KNOWN,
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::Ident,
};

// Temporary representation, should be promoted to `CallExpression`.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct IndexExpression {
    pub base: Box<Expression>,
    pub index: Box<Expression>,
    /// Whether the indexed place is written through, so the call needs `IndexMut` and the
    /// derefs reaching the base need `DerefMut`.
    ///
    /// Neither the call nor the deref nodes exist until `promote` builds them, so the flag is
    /// recorded here at construction and handed to them when they are built.
    pub is_mutable_place: bool,
    /// Span of the opening bracket, which an indexing failure is reported against.
    pub bracket_span: Span,
    pub span: Span,
}

/// How one `Index` dispatch is performed, and what it yields.
struct IndexDispatch {
    /// `Index::index` or `IndexMut::index_mut` implementation.
    method: MethodDefinition,
    /// Whether the dispatch goes through `IndexMut`.
    mutable: bool,
    /// The `Idx` the selected impl was written with.
    index_type: Type,
    /// Type of `a[i]`, from `Index::Output`.
    output: Type,
}

/// Information about index operation on a type.
enum IndexInfo {
    /// Nothing can be said yet: the base type is not settled enough to tell even the `Idx`,
    /// or several `Index<_>` impls still match. Ask again on a later iteration.
    Unknown,
    /// Every impl that could still apply to a half-inferred base type is indexed by this
    /// `Idx`, so the index can be inferred, but the call cannot be bound yet.
    IndexTypeOnly(Type),
    /// No `Index` impl. Whether that is an error is the caller's decision.
    NoIndex,
    /// `Index` is implemented but `IndexMut` is not, and a mutable use was asked for.
    NoIndexMut,
    Found(IndexDispatch),
}

/// `Index<Idx>` or `IndexMut<Idx>` -- both take the index type as their one argument.
fn index_trait(
    context: &AnalysisContext<'_>,
    mutable: bool,
    index_type: &Type,
) -> Result<TraitInstance> {
    let path = if mutable {
        &WELL_KNOWN.traits.index_mut
    } else {
        &WELL_KNOWN.traits.index
    };
    Ok(TraitInstance::new(
        context.definitions.item_graph.trait_item(path)?.clone(),
        vec![index_type.clone().into()],
    ))
}

fn method_ident(mutable: bool, span: &Span) -> Ident {
    Ident::new(if mutable { "index_mut" } else { "index" }, span.clone())
}

/// Pick the `Idx` type to index by, out of the ones the type is indexable by.
///
/// Returns `None` when the choice is not settled: either nothing is indexable by anything
/// like this index, or several candidates are and the index type is not yet inferred
/// enough to tell them apart.
fn select_index_type(candidates: &[Type], index_type: &Type) -> Option<Type> {
    if let Some(exact) = candidates.iter().find(|candidate| *candidate == index_type) {
        return Some(exact.clone());
    }
    // An unsuffixed literal is compatible with any integer `Idx`, so it cannot pick between
    // two of them -- but it does rule out the ones that are not integers at all.
    let narrowed: Vec<&Type> = if index_type
        .as_numeric()
        .is_some_and(|type_| type_.is_unknown_integer())
    {
        candidates
            .iter()
            .filter(|candidate| {
                candidate
                    .as_numeric()
                    .is_some_and(|candidate| candidate.is_known_integer())
            })
            .collect()
    } else {
        candidates.iter().collect()
    };
    // A single candidate is taken even when it does not match: unifying the index against
    // it is what reports the mismatch, and it points at the index rather than claiming the
    // type is not indexable at all.
    match narrowed.as_slice() {
        [only] => Some((*only).clone()),
        _ => None,
    }
}

/// Every integer an unsuffixed literal could turn out to be, in declaration order.
const INTEGER_TYPES: &[Type] = &[
    Type::I8,
    Type::I16,
    Type::I32,
    Type::I64,
    Type::I128,
    Type::ISIZE,
    Type::U8,
    Type::U16,
    Type::U32,
    Type::U64,
    Type::U128,
    Type::USIZE,
];

/// Which index types a generic `Index<I>` impl actually accepts.
///
/// `core` writes both of the impls that matter as `impl<T, I> Index<I> for [T] where
/// I: SliceIndex<[T]>` and `impl<T, I, const N: usize> Index<I> for [T; N] where
/// [T]: Index<I>`, so `I` is settled by nothing the impl itself says. The index expression
/// proposes instead, and the `where` clause -- checked by `trait_impl` when it substitutes
/// the impl -- is what accepts or rejects. For a slice only `usize` and the range types
/// satisfy it, which is how an unsuffixed literal ends up a `usize`.
fn accepted_index_types(
    context: &mut AnalysisContext<'_>,
    type_: &Type,
    index_type: &Type,
) -> Result<Vec<Type>> {
    // An unsuffixed literal could be any integer, so each is proposed -- whether it is the
    // index itself (`a[1]`) or a part of it (`a[1..]`, a `RangeFrom<_integer_>`).
    let mut unknowns: Vec<&Type> = Vec::new();
    for type_ in index_type.all_inner_types() {
        let is_unknown = match type_ {
            Type::Numeric(numeric) => numeric.is_unknown(),
            Type::Unknown(_) | Type::Infer => true,
            _ => false,
        };
        if is_unknown && !unknowns.contains(&type_) {
            unknowns.push(type_);
        }
    }
    let proposals: Vec<Type> = match unknowns.as_slice() {
        [] => vec![index_type.clone()],
        [Type::Numeric(numeric)] if numeric.is_unknown_integer() => {
            let unknown = unknowns[0].clone();
            INTEGER_TYPES
                .iter()
                .map(|integer| {
                    let mut mapping = ParamMapping::new();
                    mapping.insert_type_mapping(unknown.clone(), integer.clone());
                    index_type.substitute_params(context.substitution(&mapping))
                })
                .collect::<Result<_>>()?
        }
        // Nothing to propose yet. Asking now would pick an impl on the strength of a type
        // a later iteration could contradict.
        _ => return Ok(Vec::new()),
    };

    // The answer is needed now and nothing revisits it, so the `where` clause has to be
    // decided rather than taken on faith -- otherwise a half-inferred `[T; N]` accepts every
    // integer, `[T]: Index<i8>` being undecidable for as long as `T` is.
    let definitions = context.definitions.with_strict_bounds();
    let mut accepted = Vec::new();
    for proposal in &proposals {
        let instance = index_trait(context, false, proposal)?;
        if definitions
            .trait_impl(
                type_,
                TraitRequest::Instance(&instance),
                context.knowns,
                ErrorLevel::Minimal,
            )
            .is_ok()
        {
            accepted.push(proposal.clone());
        }
    }
    Ok(accepted)
}

/// How `type_` is indexed by `index_type`. `mutable` selects `IndexMut` over `Index`.
fn index_lookup(
    context: &mut AnalysisContext<'_>,
    type_: &Type,
    index_type: &Type,
    mutable: bool,
    span: &Span,
) -> Result<IndexInfo> {
    // Binding the call to whatever impl happens to match a half-inferred base type would
    // commit to it, so while the base is unsettled the answer stops at the `Idx`: the
    // candidates below are collected by asking which `Index<I>` impls apply, and an impl
    // ruled out by a bound that cannot hold for any `T` is ruled out already. The index
    // type is deliberately not checked -- an unsuffixed literal is inferred *from* the
    // impl that turns up here.
    let base_is_settled = !type_.has_inference_variables();
    let error_level = context.error_level;

    let impls_from_bounds = context.knowns.trait_impls(type_);
    let mut candidates_from_bounds: Vec<Type> = Vec::new();
    for instance in &impls_from_bounds {
        let path = instance.trait_().trait_path();
        // `IndexMut<Idx>: Index<Idx>`, so a mutable bound proves the shared one as well.
        // The two are deduplicated because a body may well declare both, and a pair of
        // identical candidates would look as ambiguous as two genuinely different ones.
        if path != &WELL_KNOWN.traits.index && path != &WELL_KNOWN.traits.index_mut {
            continue;
        }
        if let Some(ParameterValue::Type(param)) = instance.params().first()
            && !candidates_from_bounds.contains(param)
        {
            candidates_from_bounds.push(param.clone());
        }
    }
    if !candidates_from_bounds.is_empty() {
        let Some(index_type) = select_index_type(&candidates_from_bounds, index_type) else {
            return Ok(IndexInfo::Unknown);
        };
        if !base_is_settled {
            return Ok(IndexInfo::IndexTypeOnly(index_type));
        }
        let index = index_trait(context, false, &index_type)?;
        let wanted = if mutable {
            let wanted = index_trait(context, true, &index_type)?;
            if !impls_from_bounds.contains(&wanted) {
                return Ok(IndexInfo::NoIndexMut);
            }
            wanted
        } else {
            index.clone()
        };
        let method = wanted
            .definition(context.definitions, context.knowns, error_level)?
            .item(&method_ident(mutable, span))?
            .as_method()
            .context(error_level, "trait item is not a method")?
            .clone();
        return Ok(IndexInfo::Found(IndexDispatch {
            method,
            mutable,
            index_type,
            // `Output` is declared on `Index`, so it is named through that trait even when
            // the call itself goes through `IndexMut`.
            output: UnresolvedAssociatedType::new(
                type_.clone(),
                index,
                Ident::new("Output", span.clone()),
            )
            .into(),
        }));
    }

    // Not being indexable is an ordinary outcome here, not a failure worth a message: the
    // caller may simply be looking one `Deref` step further along.
    let Ok(impls) = context.definitions.trait_impls(
        type_,
        TraitRequest::Path(&WELL_KNOWN.traits.index),
        context.knowns,
        ErrorLevel::Minimal,
    ) else {
        return Ok(IndexInfo::NoIndex);
    };
    let mut candidates: Vec<Type> = Vec::new();
    for impl_ in &impls {
        let Some(param) = impl_
            .trait_instance()
            .params()
            .first()
            .and_then(|param| param.as_type())
        else {
            continue;
        };
        if param.is_parameter() {
            // e.g. `impl Index<I>`. In this case we need to substitute
            // candidate `I` types and see which of them satisfy the impl's bounds.
            candidates.extend(accepted_index_types(context, type_, index_type)?);
        } else {
            candidates.push(param.clone());
        }
    }
    if candidates.is_empty() {
        return Ok(IndexInfo::NoIndex);
    }
    let Some(index_type) = select_index_type(&candidates, index_type) else {
        return Ok(IndexInfo::Unknown);
    };
    if !base_is_settled {
        return Ok(IndexInfo::IndexTypeOnly(index_type));
    }

    let index = index_trait(context, false, &index_type)?;
    let index_impl = context.definitions.trait_impl(
        type_,
        TraitRequest::Instance(&index),
        context.knowns,
        ErrorLevel::Minimal,
    )?;
    // `Output` is declared on `Index`, so it is read from the `Index` impl even when the
    // call itself goes through `IndexMut`.
    let output = index_impl
        .item(&Ident::new("Output", span.clone()))?
        .as_type()
        .context(error_level, "`Index::Output` is not an associated type")?
        .type_()
        .context(error_level, "missing `Output` type in `Index` impl")?
        .clone();

    let wanted_impl = if mutable {
        let wanted = index_trait(context, true, &index_type)?;
        let Ok(impl_) = context.definitions.trait_impl(
            type_,
            TraitRequest::Instance(&wanted),
            context.knowns,
            ErrorLevel::Minimal,
        ) else {
            return Ok(IndexInfo::NoIndexMut);
        };
        impl_
    } else {
        index_impl
    };
    // Missing method here is an internal error because we validate the impl before adding
    // it to `package.trait_impls`.
    let method = wanted_impl.method(&method_ident(mutable, span))?.clone();

    Ok(IndexInfo::Found(IndexDispatch {
        method,
        mutable,
        index_type,
        output,
    }))
}

/// Look past references and `Deref` impls until a type turns up that can be indexed.
///
/// Returns the sequence of resolved steps to reach the index impl.
fn find_index_impl(
    context: &mut AnalysisContext<'_>,
    base_type: &Type,
    index_type: &Type,
    mutable: bool,
    span: &Span,
) -> Result<(Vec<DerefStep>, IndexInfo)> {
    // Finding nothing along the chain means the base is not indexable -- unless it is not
    // settled yet, in which case the type it settles on may well be.
    let not_found = || {
        if base_type.has_inference_variables() {
            IndexInfo::Unknown
        } else {
            IndexInfo::NoIndex
        }
    };
    let mut steps = Vec::new();
    let mut current = base_type.clone();
    loop {
        match index_lookup(context, &current, index_type, mutable, span)? {
            IndexInfo::NoIndex => {
                // Continue to deref lookup.
            }
            info @ (IndexInfo::Unknown
            | IndexInfo::IndexTypeOnly(_)
            | IndexInfo::NoIndexMut
            | IndexInfo::Found(_)) => {
                return Ok((steps, info));
            }
        }
        if steps.len() >= MAX_AUTODEREF_STEPS {
            return Ok((steps, not_found()));
        }
        match deref_lookup(context, &current, mutable, DerefPurpose::Auto, span)? {
            TypeDerefInfo::Step(step) => {
                current = step.target.clone();
                steps.push(step);
            }
            // The chain to an indexable type cannot be walked mutably, which is the same
            // complaint as the indexable type not being mutably indexable.
            TypeDerefInfo::NoDerefMut => return Ok((steps, IndexInfo::NoIndexMut)),
            TypeDerefInfo::Unknown => return Ok((steps, IndexInfo::Unknown)),
            TypeDerefInfo::NoDeref => return Ok((steps, not_found())),
        }
    }
}

impl IndexExpression {
    pub fn new(
        span: &Span,
        bracket_span: &Span,
        base: &scoped::Expr,
        index: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new(base, context)?),
            index: Box::new(Expression::new(index, context)?),
            is_mutable_place: false,
            bracket_span: bracket_span.clone(),
            span: span.clone(),
        })
    }

    /// Where to point at when the operator itself is at fault.
    fn bracket_span(&self) -> Span {
        self.bracket_span.clone()
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        results.add(self.base.resolve(context));
        results.add(self.index.resolve(context));

        // Only the types are settled here; the base is left as the user wrote it, and
        // `promote` is what rewrites it. By then `is_mutable_place` is final -- a receiver
        // only learns it is written through once the method call around it promotes, which
        // cannot happen before this node has published its `Output`.
        //
        // The lookup asks for the shared `Index`: `Idx` and `Output` are declared there, and
        // they are the same whichever of the two traits the call ends up going through.
        let span = self.bracket_span();
        let Some((_, info)) = results.add_value(find_index_impl(
            context,
            &self.base.type_,
            &self.index.type_,
            false,
            &span,
        )) else {
            return results.into();
        };

        match info {
            IndexInfo::Found(found) => {
                results.add(context.equalize_types(
                    &self.index.type_,
                    &self.index.span,
                    &found.index_type,
                    Some(&span),
                ));
                results.add(context.equalize_types(self_type, &self.span, &found.output, None));
            }
            IndexInfo::NoIndex => results.add(Err(Error::new(
                ErrorId::MissingOperatorTraitImplementation,
                &span,
                format!(
                    "{} cannot be indexed",
                    self.base.type_.description_for_error()
                ),
                "`Index` is not implemented",
                context.error_level,
            ))),
            // The base is not settled, so there is no `Output` to publish yet, but the
            // index is already known -- and inferring it here is what keeps an unsuffixed
            // one out of the numeric fallback, which would settle it on `i32` and leave no
            // impl that accepts it.
            IndexInfo::IndexTypeOnly(found) => results.add(context.equalize_types(
                &self.index.type_,
                &self.index.span,
                &found,
                Some(&span),
            )),
            // Not yet inferred: this is the one case worth waiting on, so report it only
            // once the loop has given up.
            IndexInfo::Unknown if !context.ensure_full_resolution => {}
            // `NoIndexMut` cannot come back from a shared lookup, but folding it in here
            // keeps the match total without an arm that claims to be unreachable.
            IndexInfo::Unknown | IndexInfo::NoIndexMut => results.add(Err(Error::new(
                ErrorId::CannotInferType,
                &span,
                format!(
                    "cannot determine how {} is indexed",
                    self.base.type_.description_for_error()
                ),
                "ambiguous index",
                context.error_level,
            ))),
        }
        results.into()
    }

    pub fn promote(&self, context: &mut AnalysisContext<'_>) -> Result<Option<ExpressionKind>> {
        // Which of the two traits applies is decided by where the expression sits, and a
        // receiver only learns it is a mutable place when the method call around it
        // promotes -- which cannot happen before this node has published its `Output`.
        // Waiting one strength level is what lets `a[i].bump()` reach `index_mut` instead
        // of committing to `index` on the pass that resolved it.
        if context.strength < 1 {
            return Ok(None);
        }
        // The index is an argument of the call about to be built, so committing to it while
        // it is still being inferred would bake in a type a later iteration could contradict.
        if self.index.type_.has_inference_variables() {
            return Ok(None);
        }
        let span = self.bracket_span();
        let (steps, info) = find_index_impl(
            context,
            &self.base.type_,
            &self.index.type_,
            self.is_mutable_place,
            &span,
        )?;
        let found = match info {
            IndexInfo::Found(found) => found,
            // The type indexes, just not mutably. `resolve` asks for the shared version, so
            // it has no complaint to make and this is the only place that can say what is
            // actually wrong.
            IndexInfo::NoIndexMut => bail!(Error::new(
                ErrorId::MissingOperatorTraitImplementation,
                &span,
                format!(
                    "{} cannot be indexed as mutable",
                    self.base.type_.description_for_error()
                ),
                "`IndexMut` is not implemented",
                context.error_level,
            )),
            // `resolve` reports the missing impl, so that it is reported once, at the right
            // strength, pointing at the brackets.
            IndexInfo::NoIndex | IndexInfo::Unknown | IndexInfo::IndexTypeOnly(_) => {
                return Ok(None);
            }
        };

        tracing::trace!(
            "dispatching index to `impl {} for {}`",
            index_trait(context, found.mutable, &found.index_type)?,
            self.base.type_,
        );

        let base = deref_steps_to_expression(
            context,
            (*self.base).clone(),
            &steps,
            self.is_mutable_place,
            &self.base.span.clone(),
        )?;
        let call = CallExpression::from_method(
            &found.method,
            vec![
                Expression::new_reference(base, found.mutable),
                (*self.index).clone(),
            ],
            &self.span,
            &self.bracket_span,
            &self.span,
            false,
            None,
            context,
        )?;

        // Like a deref, an index does not become a bare call: it is a dereference *of* one,
        // and that dereference is the place an assignment writes through.
        Ok(Some(ExpressionKind::Unary(UnaryExpression {
            base: Box::new(Expression {
                // Taken from the impl rather than from the method's return type: under an
                // `Index<Idx>` bound the declaration returns `&Self::Output`, and `Self` is
                // not this type until the body is instantiated.
                type_: RefType::new(found.output, found.mutable).into(),
                span: self.span.clone(),
                kind: call.into(),
            }),
            is_mutable_place: self.is_mutable_place,
            // The `*` around the `Index::index` call is compiler-inserted, so it takes the
            // span of the indexing expression it replaces.
            op: syn::UnOp::Deref(syn::Token![*](self.span.clone())),
            span: self.span.clone(),
        })))
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context)?),
            index: Box::new(self.index.substitute_params(context)?),
            is_mutable_place: self.is_mutable_place,
            bracket_span: self.bracket_span.clone(),
            span: self.span.clone(),
        })
    }
}
