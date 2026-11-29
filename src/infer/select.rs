use {
    crate::{
        Result,
        definitions::{ParamMapping, Parameter, ParameterValue},
        infer::{
            BuiltinAnswer, BuiltinImpl, FulfillmentContext, FulfillmentErrorKind, ImplHeader,
            ImplId, InferTable, Obligation, ObligationCause, Oracle, Predicate,
            ProjectionPredicate, TraitPredicate, UnifyError, VarKind, VarOrigin,
            fold::{substitute, substitute_trait},
            table::type_variable,
        },
        type_::{Type, UnresolvedAssociatedType},
    },
    std::sync::Arc,
};

/// How many `impl`s deep an obligation can be before it is given up on: the bounds of
/// the `impl` chosen for a bound of the `impl` chosen for a bound, and so on.
pub const DEPTH_LIMIT: usize = 128;

/// How many choices between several candidates can be open at once, each one made while
/// trying out a candidate of the one before. Past that, a choice is left ambiguous.
const WINNOW_DEPTH_LIMIT: usize = 16;

/// What is there to make a trait predicate hold.
#[derive(Debug)]
pub enum Selection {
    /// Nothing, and knowing more about the types will not change that.
    None,
    /// Exactly one thing. Whatever taking it says about the inference variables in the
    /// predicate is now in the table.
    One(Confirmation),
    /// More than one thing, or nothing that can be told apart yet. The table is as it
    /// was.
    Ambiguous,
}

/// The one candidate that makes a trait predicate hold.
#[derive(Debug)]
pub struct Confirmation {
    pub source: CandidateSource,
    /// What has to hold for the candidate to apply. The predicate holds if these do.
    pub nested: Vec<Obligation>,
}

/// Where a trait implementation comes from.
#[derive(Debug)]
pub enum CandidateSource {
    /// A predicate that holds by assumption: the one at `index` in [`Oracle::env`].
    Env { index: usize },
    /// The language.
    Builtin(BuiltinImpl),
    /// An `impl` block.
    Impl {
        header: Arc<ImplHeader>,
        /// What the parameters of the `impl` stand for, in the order it declares them.
        args: Vec<ParameterValue>,
        /// The other `impl`s that apply just as well, when there are any: `impl`s that
        /// specialize one another. They say the same about the inference variables in the
        /// predicate, so which of them provides an item can be left for when the item is
        /// needed.
        alternatives: Vec<ImplId>,
    },
}

/// What a projection predicate comes to.
#[derive(Debug)]
pub enum Projected {
    /// The associated type is the type the predicate says, if these hold.
    Done(Vec<Obligation>),
    /// It takes knowing more about the types to tell what the associated type is.
    Ambiguous,
    /// There is no such associated type: the trait is not implemented.
    NotImplemented,
    /// The associated type is another type than the predicate says.
    Mismatch(Box<UnifyError>),
}

/// An `impl` whose trait and self type were unified with a goal.
#[derive(Debug)]
pub struct ImplMatch {
    /// The inference variables that stand for the parameters of the `impl`, in the order
    /// it declares them.
    pub args: Vec<ParameterValue>,
    /// The same, as a substitution for what the `impl` says in terms of its parameters.
    pub mapping: ParamMapping,
    /// What has to hold for the trait and self type of the `impl` to be what they were
    /// unified as: they can mention associated types.
    pub obligations: Vec<Obligation>,
}

impl InferTable {
    /// Unify the trait and the self type of an `impl` with those of `goal`, with a new
    /// inference variable in place of each parameter of the `impl`.
    ///
    /// This says nothing of the bounds of the `impl`. When the `impl` does not match, the
    /// table is left with what was unified before the mismatch was found, and the caller
    /// is the one to roll it back.
    pub fn match_impl(
        &mut self,
        header: &ImplHeader,
        goal: &TraitPredicate,
        cause: &ObligationCause,
        depth: usize,
    ) -> Result<ImplMatch, Box<UnifyError>> {
        let mut mapping = ParamMapping::new();
        let mut args = Vec::new();
        for param in &header.params {
            let origin = VarOrigin::GenericParam {
                param: param.ident().clone(),
                item: "the `impl` that applies here".into(),
                use_span: cause.span().clone(),
            };
            let arg = match param {
                Parameter::Type(_) => ParameterValue::Type(self.fresh_type(origin)),
                Parameter::Const(_) => ParameterValue::Const(self.fresh_const(origin)),
            };
            mapping.insert_param_mapping(param.clone(), arg.clone());
            args.push(arg);
        }
        let self_type = self.normalize(&substitute(&mapping, &header.self_type), cause, depth + 1);
        let trait_ = self.normalize_trait(
            &substitute_trait(&mapping, &header.trait_),
            cause,
            depth + 1,
        );
        self.unify(&goal.self_type, &self_type.value)?;
        self.unify_trait(&goal.trait_, &trait_.value)?;
        let mut obligations = self_type.obligations;
        obligations.extend(trait_.obligations);
        Ok(ImplMatch {
            args,
            mapping,
            obligations,
        })
    }
}

/// Whether `predicate` is about a type that depends on a generic parameter of the code
/// being checked.
pub fn mentions_params(predicate: &TraitPredicate) -> bool {
    predicate.self_type.has_params()
        || predicate
            .trait_
            .params()
            .iter()
            .any(|value| value.has_params())
}

#[derive(Debug, Clone)]
enum Candidate {
    Env(usize),
    Builtin(BuiltinImpl),
    Impl(Arc<ImplHeader>),
}

/// A candidate whose trait and self type were unified with a goal.
struct Matched {
    source: CandidateSource,
    /// What the parameters of an `impl` stand for.
    mapping: ParamMapping,
    /// Obligations made by matching.
    obligations: Vec<Obligation>,
}

/// Selection of trait implementations for the predicates of one body.
pub struct SelectionContext<'a> {
    pub table: &'a mut InferTable,
    pub oracle: &'a dyn Oracle,
    /// The predicates for which a choice between several candidates is being made,
    /// outermost first.
    choosing_for: Vec<TraitPredicate>,
}

impl<'a> SelectionContext<'a> {
    pub fn new(table: &'a mut InferTable, oracle: &'a dyn Oracle) -> Self {
        Self {
            table,
            oracle,
            choosing_for: Vec::new(),
        }
    }

    /// Run `f` and then undo everything it did to the table.
    fn probe<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let snapshot = self.table.snapshot();
        let result = f(self);
        self.table.rollback_to(snapshot);
        result
    }

    /// Find what makes `goal` hold.
    ///
    /// Predicates that hold by assumption come first, then what the language provides,
    /// then `impl`s. A candidate is taken when it is the only one of its tier that can
    /// apply, and taking it resolves the inference variables in `goal` as far as the
    /// candidate determines them: `u8: Into<_>` cannot be decided, while `S: From<_>` with
    /// a single `impl From<u8> for S` makes the variable `u8`.
    ///
    /// `cause` and `depth` are those of the obligation `goal` is from.
    pub fn select(
        &mut self,
        goal: &TraitPredicate,
        cause: &ObligationCause,
        depth: usize,
    ) -> Result<Selection> {
        self.select_from(goal, cause, depth, true)
    }

    /// [`Self::select`], leaving out what holds by assumption unless `with_assumptions`
    /// is set.
    fn select_from(
        &mut self,
        goal: &TraitPredicate,
        cause: &ObligationCause,
        depth: usize,
        with_assumptions: bool,
    ) -> Result<Selection> {
        let goal = self.table.resolve_trait_predicate(goal);
        // Anything can still be said about a type that is not known at all. A numeric
        // variable is different: there are only so many types it can be.
        if let Some((_, VarKind::General)) = type_variable(&goal.self_type) {
            return Ok(Selection::Ambiguous);
        }

        let assumed = self
            .oracle
            .env()
            .iter()
            .enumerate()
            .filter_map(|(index, predicate)| match predicate {
                Predicate::Trait(assumed) => {
                    if assumed.trait_.trait_() == goal.trait_.trait_() {
                        Some(Candidate::Env(index))
                    } else {
                        None
                    }
                }
                Predicate::Projection(_) => None,
            })
            .collect();
        if with_assumptions {
            let selection = self.choose(&goal, assumed, cause, depth)?;
            if !matches!(selection, Selection::None) {
                return Ok(selection);
            }
        }

        match self.oracle.builtin(&goal)? {
            BuiltinAnswer::NotBuiltin => {}
            BuiltinAnswer::Holds(impl_) => {
                return self.choose(&goal, vec![Candidate::Builtin(impl_)], cause, depth);
            }
            BuiltinAnswer::Refuted => return Ok(Selection::None),
            BuiltinAnswer::Ambiguous => return Ok(Selection::Ambiguous),
        }

        let impls = self
            .oracle
            .impls(&goal)?
            .into_iter()
            .map(Candidate::Impl)
            .collect();
        self.choose(&goal, impls, cause, depth)
    }

    /// Select among `candidates`, which are all there is to make `goal` hold.
    fn choose(
        &mut self,
        goal: &TraitPredicate,
        candidates: Vec<Candidate>,
        cause: &ObligationCause,
        depth: usize,
    ) -> Result<Selection> {
        let mut candidates: Vec<Candidate> = candidates
            .into_iter()
            .filter(|candidate| {
                self.probe(|this| this.match_candidate(goal, candidate, cause, depth).is_ok())
            })
            .collect();
        // A single candidate is taken without asking whether its bounds hold. They become
        // obligations, and one that fails is reported as the bound that it is, which says
        // more than "not implemented". With several candidates, the bounds are what is
        // left to tell them apart.
        if candidates.len() > 1 {
            if self.choosing_for.contains(goal) || self.choosing_for.len() >= WINNOW_DEPTH_LIMIT {
                return Ok(Selection::Ambiguous);
            }
            self.choosing_for.push(goal.clone());
            let kept = self.winnow(goal, candidates, cause, depth);
            self.choosing_for.pop();
            candidates = kept?;
        }
        let Some(first) = candidates.first() else {
            return Ok(Selection::None);
        };
        // Several candidates that say the same about the variables in the goal are as
        // good as one: these are `impl`s that specialize one another, or an assumption
        // that is stated twice.
        let outcome_of = |this: &mut Self, candidate: &Candidate| {
            this.probe(|this| {
                let matched = this.match_candidate(goal, candidate, cause, depth).is_ok();
                (matched, this.table.resolve_trait_predicate(goal))
            })
        };
        let first_outcome = outcome_of(self, first);
        let same_outcome = candidates[1..]
            .iter()
            .all(|candidate| outcome_of(self, candidate) == first_outcome);
        if !same_outcome {
            return Ok(Selection::Ambiguous);
        }
        let Ok(matched) = self.match_candidate(goal, first, cause, depth) else {
            return Ok(Selection::None);
        };
        let mut confirmation = self.confirm(matched, cause, depth);
        if let CandidateSource::Impl { alternatives, .. } = &mut confirmation.source {
            *alternatives = candidates[1..]
                .iter()
                .filter_map(|candidate| match candidate {
                    Candidate::Impl(header) => Some(header.id),
                    Candidate::Env(_) | Candidate::Builtin(_) => None,
                })
                .collect();
            // Which of them provides an item is decided later, and each has bounds of its
            // own. That each can apply is what `winnow` has found out.
            if !alternatives.is_empty() {
                confirmation.nested.clear();
            }
        }
        Ok(Selection::One(confirmation))
    }

    /// The candidates whose bounds do not rule them out.
    fn winnow(
        &mut self,
        goal: &TraitPredicate,
        candidates: Vec<Candidate>,
        cause: &ObligationCause,
        depth: usize,
    ) -> Result<Vec<Candidate>> {
        let mut kept = Vec::new();
        for candidate in candidates {
            let may_apply = self.probe(|this| {
                let Ok(matched) = this.match_candidate(goal, &candidate, cause, depth) else {
                    return Ok(false);
                };
                let confirmation = this.confirm(matched, cause, depth);
                let mut fulfillment = FulfillmentContext::new();
                fulfillment.register_all(confirmation.nested);
                let errors = fulfillment.process(this)?;
                // Giving up on a bound says nothing about whether it holds.
                crate::Result::Ok(
                    errors
                        .iter()
                        .all(|error| matches!(error.kind, FulfillmentErrorKind::Overflow)),
                )
            })?;
            if may_apply {
                kept.push(candidate);
            }
        }
        Ok(kept)
    }

    /// Unify the trait and the self type of `candidate` with those of `goal`.
    fn match_candidate(
        &mut self,
        goal: &TraitPredicate,
        candidate: &Candidate,
        cause: &ObligationCause,
        depth: usize,
    ) -> Result<Matched, Box<UnifyError>> {
        match candidate {
            Candidate::Env(index) => {
                let Some(Predicate::Trait(assumed)) = self.oracle.env().get(*index) else {
                    unreachable!("candidates are made from trait predicates of the environment");
                };
                self.table.unify(&goal.self_type, &assumed.self_type)?;
                self.table.unify_trait(&goal.trait_, &assumed.trait_)?;
                Ok(Matched {
                    source: CandidateSource::Env { index: *index },
                    mapping: ParamMapping::new(),
                    obligations: Vec::new(),
                })
            }
            Candidate::Builtin(impl_) => {
                let trait_ = self.table.normalize_trait(&impl_.trait_, cause, depth + 1);
                self.table.unify_trait(&goal.trait_, &trait_.value)?;
                Ok(Matched {
                    source: CandidateSource::Builtin(impl_.clone()),
                    mapping: ParamMapping::new(),
                    obligations: trait_.obligations,
                })
            }
            Candidate::Impl(header) => {
                let matched = self.table.match_impl(header, goal, cause, depth)?;
                Ok(Matched {
                    source: CandidateSource::Impl {
                        header: header.clone(),
                        args: matched.args,
                        alternatives: Vec::new(),
                    },
                    mapping: matched.mapping,
                    obligations: matched.obligations,
                })
            }
        }
    }

    /// What has to hold for a matched candidate to apply.
    fn confirm(&mut self, matched: Matched, cause: &ObligationCause, depth: usize) -> Confirmation {
        let mut nested = matched.obligations;
        match &matched.source {
            CandidateSource::Env { .. } => {}
            CandidateSource::Builtin(impl_) => {
                for predicate in &impl_.nested {
                    let predicate = self.table.normalize_predicate(predicate, cause, depth + 1);
                    nested.extend(predicate.obligations);
                    nested.push(Obligation::new(predicate.value, cause.clone(), depth + 1));
                }
            }
            CandidateSource::Impl { header, .. } => {
                for bound in &header.bounds {
                    let cause = cause.nested(bound.span.clone());
                    let predicate = self.table.normalize_predicate(
                        &bound.predicate.substitute(&matched.mapping),
                        &cause,
                        depth + 1,
                    );
                    nested.extend(predicate.obligations);
                    nested.push(Obligation::new(predicate.value, cause, depth + 1));
                }
            }
        }
        Confirmation {
            source: matched.source,
            nested,
        }
    }

    /// Find out what the associated type in `goal` is, and make it the type `goal` says
    /// it is.
    ///
    /// The associated type is taken from whatever makes its trait hold for its self type:
    /// an assumed equality such as `T: Iterator<Item = u8>`, the language, or the `impl`.
    /// When that defines nothing -- `T: Iterator` and no more is known about `T` -- the
    /// associated type is a type of its own, and that is what `goal` has to say it is.
    pub fn project(
        &mut self,
        goal: &ProjectionPredicate,
        cause: &ObligationCause,
        depth: usize,
    ) -> Result<Projected> {
        let projection = self.table.resolve_projection(&goal.projection);
        let trait_goal = TraitPredicate {
            self_type: projection.self_type().clone(),
            trait_: projection.trait_().clone(),
        };
        let confirmation = match self.select(&trait_goal, cause, depth)? {
            Selection::None => {
                // Whether a bound on a generic parameter holds is not decided where the
                // parameter is declared but where it is given a value: a generic body may
                // use `<T as Tr>::A` without `T: Tr` being among its bounds. Until then the
                // associated type is a type of its own.
                if mentions_params(&trait_goal) {
                    return match self.table.unify(&goal.value, &Type::from(projection)) {
                        Ok(()) => Ok(Projected::Done(Vec::new())),
                        Err(error) => Ok(Projected::Mismatch(error)),
                    };
                }
                return Ok(Projected::NotImplemented);
            }
            Selection::Ambiguous => return Ok(Projected::Ambiguous),
            Selection::One(confirmation) => confirmation,
        };
        let Confirmation { source, mut nested } = confirmation;
        // An assumed equality says what the associated type is whatever makes the trait
        // hold.
        let assumed = self.assumed_value(&projection);
        let source = match (&assumed, source) {
            // The trait is assumed to hold and nothing is assumed about the associated
            // type. An `impl` that applies as well defines it all the same: what makes
            // `[T; N]: Index<I>` hold inside the `impl` of that very trait is the `impl`.
            (None, CandidateSource::Env { .. }) => {
                match self.select_from(&trait_goal, cause, depth, false)? {
                    Selection::One(beyond) => {
                        nested.extend(beyond.nested);
                        Some(beyond.source)
                    }
                    Selection::None | Selection::Ambiguous => None,
                }
            }
            (None, source) => Some(source),
            (Some(_), _) => None,
        };
        let defined = match &source {
            None | Some(CandidateSource::Env { .. }) => assumed,
            Some(CandidateSource::Builtin(impl_)) => impl_
                .bindings
                .iter()
                .find(|(ident, _)| ident == projection.ident())
                .map(|(_, type_)| {
                    let type_ = self.table.normalize(type_, cause, depth + 1);
                    nested.extend(type_.obligations);
                    type_.value
                }),
            // With `impl`s that specialize one another, the first one is asked. An
            // associated type that a more specific `impl` redefines would be missed here.
            Some(CandidateSource::Impl { header, args, .. }) => {
                match self
                    .oracle
                    .impl_associated_type(header.id, projection.ident())?
                {
                    Some(type_) => {
                        let mapping = ParamMapping::from_param_pairs(
                            header.params.iter().cloned().zip(args.iter().cloned()),
                        );
                        let type_ =
                            self.table
                                .normalize(&substitute(&mapping, &type_), cause, depth + 1);
                        nested.extend(type_.obligations);
                        Some(type_.value)
                    }
                    None => None,
                }
            }
        };
        let found = match defined {
            Some(type_) => type_,
            None => Type::from(self.table.resolve_projection(&projection)),
        };
        match self.table.unify(&goal.value, &found) {
            Ok(()) => Ok(Projected::Done(nested)),
            Err(error) => Ok(Projected::Mismatch(error)),
        }
    }

    /// What `projection` is assumed to be: the type an assumed projection predicate
    /// equates it to.
    fn assumed_value(&mut self, projection: &UnresolvedAssociatedType) -> Option<Type> {
        let oracle = self.oracle;
        for predicate in oracle.env() {
            let Predicate::Projection(assumed) = predicate else {
                continue;
            };
            if assumed.projection.ident() != projection.ident() {
                continue;
            }
            let snapshot = self.table.snapshot();
            let matches = self
                .table
                .unify(projection.self_type(), assumed.projection.self_type())
                .is_ok()
                && self
                    .table
                    .unify_trait(projection.trait_(), assumed.projection.trait_())
                    .is_ok();
            if matches {
                self.table.commit(snapshot);
                return Some(assumed.value.clone());
            }
            self.table.rollback_to(snapshot);
        }
        None
    }
}
