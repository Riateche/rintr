use {
    crate::{
        Result,
        definitions::ParameterValue,
        infer::{
            InferTable, Obligation, Predicate, Projected, Selection, SelectionContext,
            TraitPredicate, UnifyError, select::DEPTH_LIMIT,
        },
        type_::Type,
    },
    std::{collections::HashSet, mem},
};

/// An obligation that does not hold.
#[derive(Debug)]
pub struct FulfillmentError {
    /// The obligation, with its predicate resolved as far as it was known when the error
    /// was found.
    pub obligation: Obligation,
    pub kind: FulfillmentErrorKind,
}

#[derive(Debug)]
pub enum FulfillmentErrorKind {
    /// The trait is not implemented.
    Unsatisfied,
    /// The associated type is not the type it has to be.
    Mismatch(Box<UnifyError>),
    /// The obligation is too many `impl`s away from the code that needs it, and was
    /// given up on.
    Overflow,
}

#[derive(Debug)]
struct Pending {
    obligation: Obligation,
    /// The inference variables in the predicate when it was last found ambiguous. `None`
    /// if it has not been looked at.
    stalled_on: Option<Vec<ParameterValue>>,
}

impl Pending {
    /// Whether looking at the obligation again would find what was found the last time:
    /// none of the variables it was waiting for has been resolved.
    fn is_stalled(&self, table: &InferTable) -> bool {
        let Some(stalled_on) = &self.stalled_on else {
            return false;
        };
        // Ambiguous without a variable to wait for: there is nothing to tell when to
        // look again.
        !stalled_on.is_empty()
            && stalled_on.iter().all(|variable| match variable {
                ParameterValue::Type(type_) => table.shallow_resolve(type_) == *type_,
                ParameterValue::Const(value) => table.shallow_resolve_const(value) == *value,
                ParameterValue::Region(_) => true,
            })
    }
}

enum Outcome {
    /// Holds if these do.
    Done(Vec<Obligation>),
    /// Cannot be told until one of these variables is resolved.
    Ambiguous(Vec<ParameterValue>),
    Error(FulfillmentErrorKind),
}

/// The obligations of one body that are not known to hold yet.
///
/// What is done with an obligation is recorded here and not in the inference table, so
/// rolling the table back does not bring an obligation back. Obligations that are
/// processed between a snapshot and a rollback belong in a context of their own.
#[derive(Debug, Default)]
pub struct FulfillmentContext {
    pending: Vec<Pending>,
    /// Predicates without inference variables that have been taken up. One that comes up
    /// again is not looked at again, which is also what ends a cycle of `impl`s that
    /// require each other.
    seen: HashSet<Predicate>,
    /// The obligations for a closure to implement a trait that were found to hold. Which
    /// of the `Fn` traits a closure implements is not known while the surrounding body is
    /// checked, so these were taken to hold and are for the checker to verify.
    closure_bounds: Vec<Obligation>,
}

impl FulfillmentContext {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, obligation: Obligation) {
        self.pending.push(Pending {
            obligation,
            stalled_on: None,
        });
    }

    pub fn register_all(&mut self, obligations: impl IntoIterator<Item = Obligation>) {
        for obligation in obligations {
            self.register(obligation);
        }
    }

    /// The obligations that neither hold nor fail as far as is known, in the order they
    /// were registered in.
    pub fn pending(&self) -> impl Iterator<Item = &Obligation> {
        self.pending.iter().map(|pending| &pending.obligation)
    }

    /// The obligations for a closure to implement a trait that were found to hold since
    /// this was last asked.
    pub fn take_closure_bounds(&mut self) -> Vec<Obligation> {
        mem::take(&mut self.closure_bounds)
    }

    /// Decide every obligation that can be decided with what the table knows, resolving
    /// inference variables wherever an obligation leaves a single possibility. Returns the
    /// obligations found not to hold. The ones that cannot be decided yet stay
    /// [pending](Self::pending).
    pub fn process(
        &mut self,
        selection: &mut SelectionContext<'_>,
    ) -> Result<Vec<FulfillmentError>> {
        let mut errors = Vec::new();
        loop {
            // An obligation that is decided can resolve variables that others wait for,
            // and can bring obligations of its own.
            let mut progress = false;
            for mut pending in mem::take(&mut self.pending) {
                if pending.is_stalled(selection.table) {
                    self.pending.push(pending);
                    continue;
                }
                let predicate = selection
                    .table
                    .resolve_predicate(&pending.obligation.predicate);
                match self.process_one(selection, &pending.obligation, &predicate)? {
                    Outcome::Done(nested) => {
                        progress = true;
                        if let Predicate::Trait(TraitPredicate {
                            self_type: Type::Closure(_),
                            ..
                        }) = &predicate
                        {
                            self.closure_bounds.push(Obligation {
                                predicate,
                                ..pending.obligation
                            });
                        }
                        self.register_all(nested);
                    }
                    Outcome::Ambiguous(variables) => {
                        pending.stalled_on = Some(variables);
                        self.pending.push(pending);
                    }
                    Outcome::Error(kind) => {
                        progress = true;
                        errors.push(FulfillmentError {
                            obligation: Obligation {
                                predicate: selection
                                    .table
                                    .resolve_predicate(&pending.obligation.predicate),
                                ..pending.obligation
                            },
                            kind,
                        });
                    }
                }
            }
            if !progress {
                return Ok(errors);
            }
        }
    }

    fn process_one(
        &mut self,
        selection: &mut SelectionContext<'_>,
        obligation: &Obligation,
        predicate: &Predicate,
    ) -> Result<Outcome> {
        if obligation.depth > DEPTH_LIMIT {
            return Ok(Outcome::Error(FulfillmentErrorKind::Overflow));
        }
        if !predicate.has_unknowns() && !self.seen.insert(predicate.clone()) {
            return Ok(Outcome::Done(Vec::new()));
        }
        let outcome = match predicate {
            Predicate::Trait(goal) => {
                match selection.select(goal, &obligation.cause, obligation.depth)? {
                    Selection::None => Outcome::Error(FulfillmentErrorKind::Unsatisfied),
                    Selection::One(confirmation) => Outcome::Done(confirmation.nested),
                    Selection::Ambiguous => Outcome::Ambiguous(predicate.variables()),
                }
            }
            Predicate::Projection(goal) => {
                match selection.project(goal, &obligation.cause, obligation.depth)? {
                    Projected::Done(nested) => Outcome::Done(nested),
                    Projected::Ambiguous => Outcome::Ambiguous(predicate.variables()),
                    Projected::NotImplemented => Outcome::Error(FulfillmentErrorKind::Unsatisfied),
                    Projected::Mismatch(error) => {
                        Outcome::Error(FulfillmentErrorKind::Mismatch(error))
                    }
                }
            }
        };
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::{
            definitions::{TraitInstance, TraitItem},
            infer::{
                BuiltinAnswer, BuiltinImpl, ObligationCause, TraitPredicate,
                test_utils::{
                    FakeOracle, cause, equates, implements, origin, param, projection, struct_type,
                    trait_, trait_item, tuple,
                },
            },
            type_::{FnType, Type},
        },
        proc_macro2::Span,
        syn::Ident,
    };

    /// A body being checked against the program `oracle` describes.
    struct Body {
        oracle: FakeOracle,
        table: InferTable,
        fulfillment: FulfillmentContext,
    }

    impl Body {
        fn new(oracle: FakeOracle) -> Self {
            Self {
                oracle,
                table: InferTable::new(),
                fulfillment: FulfillmentContext::new(),
            }
        }

        fn require(&mut self, predicate: Predicate) {
            self.fulfillment
                .register(Obligation::new(predicate, cause(), 0));
        }

        fn process(&mut self) -> Vec<FulfillmentError> {
            self.fulfillment
                .process(&mut SelectionContext::new(&mut self.table, &self.oracle))
                .unwrap()
        }

        fn process_ok(&mut self) {
            let errors = self.process();
            assert!(errors.is_empty(), "{errors:?}");
        }

        fn pending(&self) -> usize {
            self.fulfillment.pending().count()
        }

        /// The type `type_` stands for once its associated types are worked out.
        fn normalize(&mut self, type_: &Type) -> Type {
            let normalized = self.table.normalize(type_, &cause(), 0);
            self.fulfillment.register_all(normalized.obligations);
            normalized.value
        }
    }

    fn s() -> Type {
        struct_type("S", vec![])
    }

    fn wrap(type_: Type) -> Type {
        struct_type("Wrap", vec![type_])
    }

    fn simple(item: &TraitItem) -> TraitInstance {
        trait_(item, vec![])
    }

    #[test]
    fn the_only_impl_decides_the_arguments_of_the_trait() {
        let from = trait_item("From", &["T"]);
        let mut oracle = FakeOracle::default();
        oracle.add_impl(vec![], s(), trait_(&from, vec![Type::U8]), vec![], vec![]);
        let mut body = Body::new(oracle);
        let source = body.table.fresh_type(origin());
        body.require(implements(s(), &from, vec![source.clone()]));
        body.process_ok();
        assert_eq!(body.pending(), 0);
        assert_eq!(body.table.resolve(&source), Type::U8);
    }

    #[test]
    fn a_trait_that_is_not_implemented_is_an_error() {
        let clone = trait_item("Clone", &[]);
        let mut oracle = FakeOracle::default();
        oracle.add_impl(vec![], s(), simple(&clone), vec![], vec![]);
        let mut body = Body::new(oracle);
        body.require(implements(Type::U8, &clone, vec![]));
        body.require(implements(s(), &clone, vec![]));
        let errors = body.process();
        assert_eq!(errors.len(), 1);
        assert!(matches!(errors[0].kind, FulfillmentErrorKind::Unsatisfied));
        assert_eq!(
            errors[0].obligation.predicate,
            implements(Type::U8, &clone, vec![])
        );
        assert_eq!(body.pending(), 0);
    }

    #[test]
    fn an_unknown_self_type_waits_until_it_is_known() {
        let clone = trait_item("Clone", &[]);
        let mut oracle = FakeOracle::default();
        oracle.add_impl(vec![], s(), simple(&clone), vec![], vec![]);
        let mut body = Body::new(oracle);
        let a = body.table.fresh_type(origin());
        let b = body.table.fresh_type(origin());
        body.require(implements(a.clone(), &clone, vec![]));
        body.require(implements(b.clone(), &clone, vec![]));
        body.process_ok();
        // A single `impl` of the trait is no reason to assume that the type is `S`.
        assert_eq!(body.table.resolve(&a), a);
        assert_eq!(body.pending(), 2);

        body.table.unify(&a, &s()).unwrap();
        body.process_ok();
        assert_eq!(body.pending(), 1);

        body.table.unify(&b, &Type::U8).unwrap();
        let errors = body.process();
        assert_eq!(errors.len(), 1);
        assert_eq!(body.pending(), 0);
    }

    #[test]
    fn a_waiting_obligation_is_looked_at_again_only_when_its_variables_change() {
        let tr = trait_item("Tr", &["T"]);
        let mut oracle = FakeOracle::default();
        oracle.add_impl(vec![], s(), trait_(&tr, vec![Type::U8]), vec![], vec![]);
        oracle.add_impl(vec![], s(), trait_(&tr, vec![Type::U16]), vec![], vec![]);
        let mut body = Body::new(oracle);
        let arg = body.table.fresh_type(origin());
        let unrelated = body.table.fresh_type(origin());
        body.require(implements(s(), &tr, vec![arg.clone()]));
        body.process_ok();
        assert_eq!(body.pending(), 1);
        assert_eq!(body.table.resolve(&arg), arg);
        let queries = body.oracle.impl_queries.get();

        body.table.unify(&unrelated, &Type::BOOL).unwrap();
        body.process_ok();
        assert_eq!(body.oracle.impl_queries.get(), queries);

        body.table.unify(&arg, &Type::U16).unwrap();
        body.process_ok();
        assert_eq!(body.pending(), 0);
        assert!(body.oracle.impl_queries.get() > queries);
    }

    #[test]
    fn an_integer_literal_waits_for_its_type() {
        let tr = trait_item("Tr", &[]);
        let mut oracle = FakeOracle::default();
        oracle.add_impl(vec![], Type::U8, simple(&tr), vec![], vec![]);
        oracle.add_impl(vec![], Type::I64, simple(&tr), vec![], vec![]);
        oracle.add_impl(vec![], Type::BOOL, simple(&tr), vec![], vec![]);
        let mut body = Body::new(oracle);
        let literal = body.table.fresh_integer(origin());
        body.require(implements(literal.clone(), &tr, vec![]));
        body.process_ok();
        assert_eq!(body.pending(), 1);
        assert_eq!(body.table.resolve(&literal), literal);

        body.table.unify(&literal, &Type::I64).unwrap();
        body.process_ok();
        assert_eq!(body.pending(), 0);
    }

    #[test]
    fn an_integer_literal_takes_the_only_integer_type_that_fits() {
        let tr = trait_item("Tr", &[]);
        let mut oracle = FakeOracle::default();
        oracle.add_impl(vec![], Type::U8, simple(&tr), vec![], vec![]);
        oracle.add_impl(vec![], Type::BOOL, simple(&tr), vec![], vec![]);
        let mut body = Body::new(oracle);
        let literal = body.table.fresh_integer(origin());
        body.require(implements(literal.clone(), &tr, vec![]));
        body.process_ok();
        assert_eq!(body.table.resolve(&literal), Type::U8);
    }

    #[test]
    fn the_bounds_of_the_chosen_impl_have_to_hold() {
        let clone = trait_item("Clone", &[]);
        let (t_param, t) = param("T");
        let mut oracle = FakeOracle::default();
        oracle.add_impl(vec![], s(), simple(&clone), vec![], vec![]);
        oracle.add_impl(
            vec![t_param],
            wrap(t.clone()),
            simple(&clone),
            vec![implements(t, &clone, vec![])],
            vec![],
        );
        let mut body = Body::new(oracle);
        body.require(implements(wrap(wrap(s())), &clone, vec![]));
        body.process_ok();
        assert_eq!(body.pending(), 0);

        body.require(implements(wrap(wrap(Type::U8)), &clone, vec![]));
        let errors = body.process();
        assert_eq!(errors.len(), 1);
        let error = &errors[0];
        assert_eq!(
            error.obligation.predicate,
            implements(Type::U8, &clone, vec![])
        );
        assert_eq!(error.obligation.depth, 2);
        assert_eq!(error.obligation.cause.bound_spans().len(), 2);
        assert!(matches!(
            error.obligation.cause,
            ObligationCause::ImplBound { .. }
        ));
    }

    #[test]
    fn an_assumption_is_enough() {
        let clone = trait_item("Clone", &[]);
        let (_, t) = param("T");
        let (_, u) = param("U");
        let mut oracle = FakeOracle::default();
        oracle.env.push(implements(t.clone(), &clone, vec![]));
        // Stated twice, as the bounds that follow from other bounds often are.
        oracle.env.push(implements(t.clone(), &clone, vec![]));
        let mut body = Body::new(oracle);
        body.require(implements(t, &clone, vec![]));
        body.process_ok();
        assert_eq!(body.pending(), 0);

        body.require(implements(u, &clone, vec![]));
        assert_eq!(body.process().len(), 1);
    }

    #[test]
    fn assumptions_are_asked_before_impls() {
        let from = trait_item("From", &["T"]);
        let (t_param, t) = param("T");
        let (_, u) = param("U");
        let mut oracle = FakeOracle::default();
        // `impl<T> From<T> for T`
        oracle.add_impl(
            vec![t_param],
            t.clone(),
            trait_(&from, vec![t]),
            vec![],
            vec![],
        );
        oracle
            .env
            .push(implements(u.clone(), &from, vec![Type::U8]));
        let mut body = Body::new(oracle);
        let source = body.table.fresh_type(origin());
        body.require(implements(u, &from, vec![source.clone()]));
        body.process_ok();
        assert_eq!(body.table.resolve(&source), Type::U8);
    }

    #[test]
    fn several_impls_are_ambiguous_until_the_arguments_tell_them_apart() {
        let tr = trait_item("Tr", &["T"]);
        let mut oracle = FakeOracle::default();
        oracle.add_impl(vec![], s(), trait_(&tr, vec![Type::U8]), vec![], vec![]);
        oracle.add_impl(vec![], s(), trait_(&tr, vec![Type::U16]), vec![], vec![]);
        let mut body = Body::new(oracle);
        let arg = body.table.fresh_type(origin());
        body.require(implements(s(), &tr, vec![arg.clone()]));
        body.process_ok();
        assert_eq!(body.pending(), 1);

        body.table.unify(&arg, &Type::BOOL).unwrap();
        assert_eq!(body.process().len(), 1);
    }

    #[test]
    fn bounds_tell_impls_apart() {
        let tr = trait_item("Tr", &["T"]);
        let a = trait_item("A", &[]);
        let b = trait_item("B", &[]);
        let (t_param, t) = param("T");
        let mut oracle = FakeOracle::default();
        // `impl<T: A> Tr<u8> for Wrap<T>` and `impl<T: B> Tr<u16> for Wrap<T>`
        oracle.add_impl(
            vec![t_param.clone()],
            wrap(t.clone()),
            trait_(&tr, vec![Type::U8]),
            vec![implements(t.clone(), &a, vec![])],
            vec![],
        );
        oracle.add_impl(
            vec![t_param],
            wrap(t.clone()),
            trait_(&tr, vec![Type::U16]),
            vec![implements(t, &b, vec![])],
            vec![],
        );
        oracle.add_impl(vec![], s(), simple(&b), vec![], vec![]);
        let mut body = Body::new(oracle);
        let arg = body.table.fresh_type(origin());
        body.require(implements(wrap(s()), &tr, vec![arg.clone()]));
        body.process_ok();
        assert_eq!(body.pending(), 0);
        assert_eq!(body.table.resolve(&arg), Type::U16);
    }

    #[test]
    fn impls_that_say_the_same_count_as_one() {
        let spec = trait_item("Spec", &["T"]);
        let (t_param, t) = param("T");
        let (u_param, u) = param("U");
        let mut oracle = FakeOracle::default();
        // `impl<T, U> Spec<U> for T` and `impl<U> Spec<U> for S`
        let general = oracle.add_impl(
            vec![t_param, u_param.clone()],
            t,
            trait_(&spec, vec![u.clone()]),
            vec![],
            vec![],
        );
        let special = oracle.add_impl(vec![u_param], s(), trait_(&spec, vec![u]), vec![], vec![]);
        let mut table = InferTable::new();
        let arg = table.fresh_type(origin());
        let goal = TraitPredicate {
            self_type: s(),
            trait_: trait_(&spec, vec![arg.clone()]),
        };
        let selection = SelectionContext::new(&mut table, &oracle)
            .select(&goal, &cause(), 0)
            .unwrap();
        let Selection::One(confirmation) = selection else {
            panic!("{selection:?}");
        };
        let crate::infer::select::CandidateSource::Impl {
            header,
            alternatives,
            ..
        } = confirmation.source
        else {
            panic!("{:?}", confirmation.source);
        };
        assert_eq!(header.id, general);
        assert_eq!(alternatives, [special]);
        assert_eq!(table.resolve(&arg), arg);
    }

    #[test]
    fn an_associated_type_is_taken_from_the_impl() {
        let iterator = trait_item("Iterator", &[]);
        let (i_param, i) = param("I");
        let mut oracle = FakeOracle::default();
        oracle.add_impl(
            vec![],
            s(),
            simple(&iterator),
            vec![],
            vec![("Item", Type::U8)],
        );
        // `impl<I: Iterator> Iterator for Wrap<I> { type Item = (bool, I::Item); }`
        oracle.add_impl(
            vec![i_param],
            wrap(i.clone()),
            simple(&iterator),
            vec![implements(i.clone(), &iterator, vec![])],
            vec![(
                "Item",
                tuple(vec![
                    Type::BOOL,
                    projection(i, &iterator, vec![], "Item").into(),
                ]),
            )],
        );
        let mut body = Body::new(oracle);
        let item = body.normalize(&Type::new_ref(
            projection(wrap(wrap(s())), &iterator, vec![], "Item").into(),
        ));
        assert!(item.has_unknowns());
        body.process_ok();
        assert_eq!(body.pending(), 0);
        assert_eq!(
            body.table.resolve(&item),
            Type::new_ref(tuple(vec![Type::BOOL, tuple(vec![Type::BOOL, Type::U8])]))
        );
    }

    #[test]
    fn an_associated_type_waits_for_its_self_type() {
        let iterator = trait_item("Iterator", &[]);
        let mut oracle = FakeOracle::default();
        oracle.add_impl(
            vec![],
            s(),
            simple(&iterator),
            vec![],
            vec![("Item", Type::U8)],
        );
        let mut body = Body::new(oracle);
        let unknown = body.table.fresh_type(origin());
        let item = body.normalize(&projection(unknown.clone(), &iterator, vec![], "Item").into());
        body.process_ok();
        assert_eq!(body.pending(), 1);
        assert_eq!(body.table.resolve(&item), item);

        body.table.unify(&unknown, &s()).unwrap();
        body.process_ok();
        assert_eq!(body.table.resolve(&item), Type::U8);
    }

    #[test]
    fn an_associated_type_of_a_missing_impl_is_an_error() {
        let iterator = trait_item("Iterator", &[]);
        let mut body = Body::new(FakeOracle::default());
        body.normalize(&projection(s(), &iterator, vec![], "Item").into());
        let errors = body.process();
        assert_eq!(errors.len(), 1);
        assert!(matches!(errors[0].kind, FulfillmentErrorKind::Unsatisfied));
    }

    #[test]
    fn an_associated_type_has_to_be_what_a_bound_says() {
        let iterator = trait_item("Iterator", &[]);
        let mut oracle = FakeOracle::default();
        oracle.add_impl(
            vec![],
            s(),
            simple(&iterator),
            vec![],
            vec![("Item", Type::U8)],
        );
        let mut body = Body::new(oracle);
        body.require(equates(
            projection(s(), &iterator, vec![], "Item"),
            Type::U8,
        ));
        body.process_ok();

        body.require(equates(
            projection(s(), &iterator, vec![], "Item"),
            Type::BOOL,
        ));
        let errors = body.process();
        assert_eq!(errors.len(), 1);
        let FulfillmentErrorKind::Mismatch(error) = &errors[0].kind else {
            panic!("{:?}", errors[0].kind);
        };
        assert_eq!(
            **error,
            UnifyError::Mismatch {
                expected: Type::BOOL,
                found: Type::U8
            }
        );
    }

    #[test]
    fn an_assumed_equality_gives_the_associated_type() {
        let iterator = trait_item("Iterator", &[]);
        let (_, t) = param("T");
        let (_, u) = param("U");
        let mut oracle = FakeOracle::default();
        // `T: Iterator<Item = u8>, U: Iterator`
        oracle.env.push(implements(t.clone(), &iterator, vec![]));
        oracle.env.push(equates(
            projection(t.clone(), &iterator, vec![], "Item"),
            Type::U8,
        ));
        oracle.env.push(implements(u.clone(), &iterator, vec![]));
        let mut body = Body::new(oracle);
        let known = body.normalize(&projection(t, &iterator, vec![], "Item").into());
        let opaque: Type = projection(u, &iterator, vec![], "Item").into();
        let rigid = body.normalize(&opaque);
        body.process_ok();
        assert_eq!(body.pending(), 0);
        assert_eq!(body.table.resolve(&known), Type::U8);
        // Nothing says what it is, so it is a type of its own.
        assert_eq!(body.table.resolve(&rigid), opaque);
    }

    #[test]
    fn the_language_can_implement_a_trait() {
        let fn_once = trait_item("FnOnce", &["Args"]);
        let sized = trait_item("Sized", &[]);
        let mut oracle = FakeOracle::default();
        let (fn_once_item, sized_item) = (fn_once.clone(), sized.clone());
        oracle.set_builtin(move |goal| {
            if goal.trait_.trait_() == &sized_item {
                if goal.self_type.is_unsized() {
                    return BuiltinAnswer::Refuted;
                }
                return BuiltinAnswer::Holds(BuiltinImpl {
                    trait_: goal.trait_.clone(),
                    nested: Vec::new(),
                    bindings: Vec::new(),
                });
            }
            if goal.trait_.trait_() == &fn_once_item
                && let Some(fn_) = goal.self_type.as_fn()
                && !fn_.is_unsafe()
            {
                return BuiltinAnswer::Holds(BuiltinImpl {
                    trait_: trait_(&fn_once_item, vec![tuple(fn_.arguments().to_vec())]),
                    nested: Vec::new(),
                    bindings: vec![(
                        Ident::new("Output", Span::call_site()),
                        fn_.return_type().clone(),
                    )],
                });
            }
            BuiltinAnswer::NotBuiltin
        });
        let mut body = Body::new(oracle);
        let pointer: Type = FnType::new(vec![Type::U8, Type::CHAR], Type::BOOL).into();
        let args = body.table.fresh_type(origin());
        let output = body
            .normalize(&projection(pointer.clone(), &fn_once, vec![args.clone()], "Output").into());
        body.require(implements(pointer.clone(), &sized, vec![]));
        body.process_ok();
        assert_eq!(body.pending(), 0);
        assert_eq!(body.table.resolve(&args), tuple(vec![Type::U8, Type::CHAR]));
        assert_eq!(body.table.resolve(&output), Type::BOOL);

        body.require(implements(Type::Str, &sized, vec![]));
        body.require(implements(pointer, &fn_once, vec![tuple(vec![Type::U8])]));
        body.require(implements(s(), &fn_once, vec![tuple(vec![])]));
        assert_eq!(body.process().len(), 3);
    }

    #[test]
    fn impls_that_require_each_other_do_not_loop() {
        let a = trait_item("A", &[]);
        let b = trait_item("B", &[]);
        let mut oracle = FakeOracle::default();
        oracle.add_impl(
            vec![],
            s(),
            simple(&a),
            vec![implements(s(), &b, vec![])],
            vec![],
        );
        oracle.add_impl(
            vec![],
            s(),
            simple(&b),
            vec![implements(s(), &a, vec![])],
            vec![],
        );
        let mut body = Body::new(oracle);
        body.require(implements(s(), &a, vec![]));
        body.process_ok();
        assert_eq!(body.pending(), 0);
    }

    #[test]
    fn bounds_that_never_end_are_given_up_on() {
        let tr = trait_item("Tr", &[]);
        let (t_param, t) = param("T");
        let mut oracle = FakeOracle::default();
        // `impl<T> Tr for Wrap<T> where Wrap<Wrap<T>>: Tr`
        oracle.add_impl(
            vec![t_param],
            wrap(t.clone()),
            simple(&tr),
            vec![implements(wrap(wrap(t)), &tr, vec![])],
            vec![],
        );
        let mut body = Body::new(oracle);
        body.require(implements(wrap(Type::U8), &tr, vec![]));
        let errors = body.process();
        assert_eq!(errors.len(), 1);
        assert!(matches!(errors[0].kind, FulfillmentErrorKind::Overflow));
        assert_eq!(body.pending(), 0);
    }
}
