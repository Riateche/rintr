use {
    crate::{
        Error, ErrorId, ErrorLevel, Result, ScopePath,
        definitions::{ParameterValue, Parameters, TraitInstance},
        error::ErrorDetail,
        infer::{
            FulfillmentContext, FulfillmentError, FulfillmentErrorKind, InferTable, Matcher,
            Obligation, ObligationCause, PackagesOracle, Predicate, SelectionContext,
            TraitPredicate, UnifyError, VarOrigin, substitute_trait,
        },
        packages::Definitions,
        type_::{Region, Type},
        type_check::{
            BindingFrames, LocalId, UnknownFactory,
            check::coerce::CoerceMany,
            context::{AnalysisContext, Closure},
            label::Label,
            resolver::AnalysisInput,
        },
        well_known::WELL_KNOWN,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::mem,
    syn::spanned::Spanned,
};

/// Something wrong with the body that was found while checking it.
enum Reported {
    Error(Error),
    /// An obligation that does not hold.
    Unfulfilled(FulfillmentError),
}

/// A loop or a labeled block that a `break` in the code being checked can leave.
pub struct BreakScope {
    pub label: Option<Label>,
    /// What the values of the `break`s that leave this construct are coerced to. `None`
    /// for a `while` or `for` loop, which a `break` cannot hand a value to.
    ///
    /// It is taken out of here for as long as a `break` is adding its value to it.
    pub coercion: Option<CoerceMany>,
    /// Whether this is a labeled block rather than a loop. A `break` with no label
    /// cannot leave a labeled block.
    pub is_labeled_block: bool,
    /// Whether a `break` that leaves this construct was seen.
    pub may_break: bool,
}

/// A cast whose types are checked once the whole body has been checked.
pub struct DeferredCast {
    /// The type of the expression that is cast.
    pub source: Type,
    pub destination: Type,
}

/// What a closure is called with and what it returns, in the types of the checker.
pub struct ClosureSignature {
    pub arguments: Vec<Type>,
    pub return_type: Type,
}

/// What an [`AnalysisContext`] refers to that the checker does not keep for itself: the
/// state of building the tree.
pub(super) struct AnalysisState {
    pub binding_frames: BindingFrames,
    pub details: Vec<ErrorDetail>,
    pub closures: IndexMap<ScopePath, Closure>,
    pub generated_scopes: u32,
}

impl AnalysisState {
    pub fn new() -> Self {
        Self {
            binding_frames: BindingFrames::new(),
            details: Vec::new(),
            closures: IndexMap::new(),
            generated_scopes: 0,
        }
    }
}

/// The operator whose call is being checked.
#[derive(Debug, Clone)]
pub struct OperatorUse {
    pub span: Span,
    /// The operator as it is written, when it is one that is written.
    pub symbol: Option<&'static str>,
    /// Whether the operator takes one operand.
    pub unary: bool,
}

/// What makes a type the expected one where a value is coerced to it, to be shown with
/// the error about a value of another type.
#[derive(Debug, Clone)]
pub struct Because {
    pub span: Span,
    pub text: String,
}

/// The state of checking one body.
pub struct Checker<'a> {
    pub definitions: Definitions<'a>,
    pub input: &'a AnalysisInput,
    /// The generic parameters that are fixed while this body is checked: its own and the
    /// ones of the trait or `impl` around it.
    pub all_params: &'a Parameters,
    pub oracle: PackagesOracle<'a>,
    pub table: InferTable,
    pub fulfillment: FulfillmentContext,
    pub locals: IndexMap<LocalId, Type>,
    /// The scope of the code being checked.
    pub scope_path: ScopePath,
    /// Whether the code being checked is only reached after an expression that never
    /// produces a value: what follows a `return`, or a call to a function returning `!`.
    pub diverges: bool,
    /// The type a `return` has to produce. `None` in a const, which cannot return.
    pub return_type: Option<Type>,
    /// What says which type the function being checked returns, for an error about a
    /// value that is returned from it and has another type.
    pub return_reason: Option<Because>,
    /// The loops and labeled blocks around the code being checked, innermost last.
    pub break_targets: Vec<BreakScope>,
    pub deferred_casts: Vec<DeferredCast>,
    /// The closures that were checked so far.
    pub closures: IndexMap<ScopePath, ClosureSignature>,
    /// How many closures the code being checked is nested in.
    pub closure_depth: usize,
    /// Whether the pattern being checked is that of a `let` without an `else`, which
    /// always matches.
    pub irrefutable_let: bool,
    /// Where the operator is whose call is being checked, for the obligation that says
    /// its trait is implemented.
    pub operator: Option<OperatorUse>,
    /// The type of the right operand of each binary operator that was checked, by where
    /// the operator is: what an error about the operator shows, whatever an `impl` that
    /// was tried for it would have wanted there.
    pub right_operands: Vec<(Span, Type)>,
    errors: Vec<Reported>,
    pub(super) analysis: AnalysisState,
}

impl<'a> Checker<'a> {
    pub(super) fn new(
        definitions: Definitions<'a>,
        input: &'a AnalysisInput,
        all_params: &'a Parameters,
        table: InferTable,
        locals: IndexMap<LocalId, Type>,
        analysis: AnalysisState,
    ) -> Self {
        Self {
            definitions,
            input,
            all_params,
            oracle: PackagesOracle::new(definitions, &input.knowns, ErrorLevel::Detailed),
            table,
            fulfillment: FulfillmentContext::new(),
            locals,
            scope_path: input.scope_path.clone(),
            diverges: false,
            return_type: None,
            return_reason: None,
            break_targets: Vec::new(),
            deferred_casts: Vec::new(),
            closures: IndexMap::new(),
            closure_depth: 0,
            irrefutable_let: false,
            operator: None,
            right_operands: Vec::new(),
            errors: Vec::new(),
            analysis,
        }
    }

    pub const ERROR_LEVEL: ErrorLevel = ErrorLevel::Detailed;

    /// Record an error in the body and go on checking.
    pub fn report(&mut self, error: Error) {
        self.errors.push(Reported::Error(error));
    }

    pub fn has_errors(&self) -> bool {
        !self.errors.is_empty()
    }

    /// How many errors were reported so far.
    pub fn error_count(&self) -> usize {
        self.errors.len()
    }

    /// Take back the type mismatches that were reported after the first `count` errors:
    /// what they say is said better by an error that is about to be reported.
    pub fn retract_mismatches_after(&mut self, count: usize) {
        let mut index = 0;
        self.errors.retain(|reported| {
            index += 1;
            if index <= count {
                return true;
            }
            match reported {
                Reported::Error(error) => error.id() != ErrorId::TypeMismatch,
                Reported::Unfulfilled(_) => true,
            }
        });
    }

    /// The errors found so far. An obligation that does not hold is described here and not
    /// where it was found, with all that was inferred about its types in the meantime.
    pub(super) fn take_errors(&mut self) -> Vec<Error> {
        let reported = mem::take(&mut self.errors);
        // A trait that is not implemented is what is wrong, whether it was the trait or
        // one of its associated types that was asked for.
        let subject = |this: &Self, error: &FulfillmentError| {
            let predicate = this.table.resolve_predicate(&error.obligation.predicate);
            // A closure that is not called the way a bound says is one thing that is
            // wrong, whichever of the `Fn` traits was asked for.
            if let Some((closure, _)) = this.closure_signature_mismatch(error) {
                return format!("signature of {closure}");
            }
            // An operator that cannot be applied is one thing that is wrong, wherever
            // in the bounds of an `impl` that was found out.
            if let Some(needs) = this.failed_operator(error) {
                return needs.to_string();
            }
            match (&error.kind, &predicate) {
                (FulfillmentErrorKind::Unsatisfied, Predicate::Projection(predicate)) => {
                    predicate.trait_predicate().to_string()
                }
                _ => predicate.to_string(),
            }
        };
        let key = |this: &Self, error: &FulfillmentError| {
            (
                subject(this, error),
                error.obligation.cause.span().byte_range(),
            )
        };
        // One use of an item can require the same thing more than once: a method of a
        // trait requires the trait as its own bound and as the bound of being its item.
        // What an operator requires is said in the words of the operator.
        let is_operator = |error: &FulfillmentError| {
            matches!(
                error.obligation.cause.root(),
                ObligationCause::Operator { .. }
            )
        };
        let by_operators: Vec<_> = reported
            .iter()
            .filter_map(|reported| match reported {
                Reported::Unfulfilled(error) if is_operator(error) => Some(subject(self, error)),
                _ => None,
            })
            .collect();
        let unfulfilled: Vec<&FulfillmentError> = reported
            .iter()
            .filter_map(|reported| match reported {
                Reported::Unfulfilled(error) => Some(error),
                Reported::Error(_) => None,
            })
            .collect();
        let implied: Vec<bool> = reported
            .iter()
            .map(|reported| match reported {
                Reported::Unfulfilled(error) => self.is_implied_by_another(error, &unfulfilled),
                Reported::Error(_) => false,
            })
            .collect();
        let mut seen = Vec::new();
        let mut errors = Vec::new();
        for (reported, implied) in reported.into_iter().zip(implied) {
            match reported {
                Reported::Error(error) => errors.push(error),
                Reported::Unfulfilled(error) => {
                    let key = key(self, &error);
                    if implied
                        || seen.contains(&key)
                        || (!is_operator(&error) && by_operators.contains(&key.0))
                    {
                        continue;
                    }
                    seen.push(key);
                    errors.push(self.fulfillment_error(&error));
                }
            }
        }
        errors
    }

    /// Run `f` with `scope` as the scope of the code being checked.
    pub fn in_scope<R>(&mut self, scope: &ScopePath, f: impl FnOnce(&mut Self) -> R) -> R {
        let outer = mem::replace(&mut self.scope_path, scope.clone());
        let result = f(self);
        self.scope_path = outer;
        result
    }

    /// An [`AnalysisContext`] for building the tree and for the helpers that take one.
    pub fn analysis(&mut self) -> AnalysisContext<'_> {
        AnalysisContext {
            definitions: self.definitions,
            syn_repr: &self.input.syn_repr,
            type_: &self.input.type_,
            all_params: self.all_params,
            knowns: &self.input.knowns,
            binding_frames: &mut self.analysis.binding_frames,
            unknown_factory: self.table.factory(),
            details: &mut self.analysis.details,
            locals: &mut self.locals,
            closures: &mut self.analysis.closures,
            pop_frame_on_drop: false,
            error_level: Self::ERROR_LEVEL,
            scope_path: self.scope_path.clone(),
            generated_scopes: &mut self.analysis.generated_scopes,
        }
    }

    /// What the tree builder recorded about the closure at `scope_path`: the types that
    /// are written on it, and a variable for each that is not.
    pub fn closure_descriptor(&self, scope_path: &ScopePath) -> Option<&Closure> {
        self.analysis.closures.get(scope_path)
    }

    /// A new variable for the type of the expression at `span`.
    pub fn fresh_type(&mut self, span: &Span) -> Type {
        self.table
            .fresh_type(VarOrigin::Expression { span: span.clone() })
    }

    /// Take a type that was built outside the checker into it: the variables in it that
    /// the table has not seen get `origin`, and every associated type is replaced by a
    /// variable that an obligation will resolve.
    pub fn import(&mut self, type_: &Type, origin: &VarOrigin, span: &Span) -> Type {
        self.table.adopt(type_, origin);
        self.normalize(type_, span)
    }

    /// `type_` with every associated type in it replaced by a variable, and the
    /// obligations that say what those variables are registered.
    pub fn normalize(&mut self, type_: &Type, span: &Span) -> Type {
        let cause = ObligationCause::Expression { span: span.clone() };
        let normalized = self.table.normalize(type_, &cause, 0);
        self.fulfillment.register_all(normalized.obligations);
        normalized.value
    }

    /// Require `predicate` to hold. The associated types in it are normalized first.
    pub fn register_predicate(&mut self, predicate: &Predicate, cause: ObligationCause) {
        let normalized = self.table.normalize_predicate(predicate, &cause, 0);
        self.fulfillment.register_all(normalized.obligations);
        self.fulfillment
            .register(Obligation::new(normalized.value, cause, 0));
    }

    /// Record where the variables standing for the generic arguments of `item` come
    /// from. `item` is how an error message names the item: "function `f`".
    pub fn adopt_generic_arguments(&mut self, params: &Parameters, item: &str, use_span: &Span) {
        for (param, value) in params.pairs() {
            let origin = VarOrigin::GenericParam {
                param: param.ident().clone(),
                item: item.to_owned(),
                use_span: use_span.clone(),
            };
            match value {
                ParameterValue::Type(type_) => self.table.adopt(type_, &origin),
                ParameterValue::Const(value) => self.table.adopt_const(value, &origin),
                ParameterValue::Region(_) => {}
            }
        }
    }

    /// Decide every pending obligation that can be decided now, which can resolve
    /// variables. The obligations found not to hold are reported.
    pub fn process_obligations(&mut self) -> Result<()> {
        let mut selection = SelectionContext::new(&mut self.table, &self.oracle);
        let errors = self.fulfillment.process(&mut selection)?;
        for error in errors {
            self.errors.push(Reported::Unfulfilled(error));
        }
        Ok(())
    }

    /// `type_` as far as it is known, after giving the pending obligations a chance to
    /// say more about it. Only the outermost layer is looked at.
    pub fn resolve_if_possible(&mut self, type_: &Type) -> Result<Type> {
        let resolved = self.table.shallow_resolve(type_);
        if !resolved.is_unknown() {
            return Ok(resolved);
        }
        self.process_obligations()?;
        Ok(self.table.shallow_resolve(type_))
    }

    /// The outermost layer of `type_`, which has to be known for what `needed_by` names
    /// -- "a field access", "a call" -- to be checked. It is an error if it is not.
    pub fn structurally_resolve(
        &mut self,
        type_: &Type,
        span: &Span,
        needed_by: &str,
    ) -> Result<Type> {
        let resolved = self.resolve_if_possible(type_)?;
        if !resolved.is_unknown() {
            return Ok(resolved);
        }
        let mut error = Error::new(
            ErrorId::CannotInferType,
            span,
            format!("type annotations needed: the type must be known for {needed_by}"),
            "cannot infer type",
            Self::ERROR_LEVEL,
        );
        let origin = self
            .table
            .fully_resolve(&resolved)
            .err()
            .and_then(|unresolved| {
                let origin = self.table.origin(unresolved.var)?;
                Some((origin.span()?, origin.description()))
            });
        if let Some((origin_span, description)) = origin {
            if origin_span.byte_range() != span.byte_range() {
                error = error.with_detail(&origin_span, format!("{description} is not known"));
            }
        }
        Err(error)
    }

    /// Make `expected` and `found` the same type. Returns whether that was possible; the
    /// table is left as it was when it was not.
    pub fn try_unify(&mut self, expected: &Type, found: &Type) -> bool {
        let snapshot = self.table.snapshot();
        if self.table.unify(expected, found).is_ok() {
            self.table.commit(snapshot);
            true
        } else {
            self.table.rollback_to(snapshot);
            false
        }
    }

    /// Make `expected` and `found` the same type, or fail with a mismatch reported at
    /// `span`, which is where `found` comes from.
    pub fn unify(&mut self, expected: &Type, found: &Type, span: &Span) -> Result<()> {
        let snapshot = self.table.snapshot();
        let error = match self.table.unify(expected, found) {
            Ok(()) => {
                self.table.commit(snapshot);
                return Ok(());
            }
            Err(error) => error,
        };
        self.table.rollback_to(snapshot);
        let expected = self.table.resolve(expected);
        let found = self.table.resolve(found);
        // The types can differ in one of their parts only, and that part is then what
        // the error points out.
        let differing = match &*error {
            UnifyError::Mismatch {
                expected: inner_expected,
                found: inner_found,
            } => {
                if *inner_expected == expected && *inner_found == found {
                    None
                } else {
                    Some((display_type(inner_expected), display_type(inner_found)))
                }
            }
            UnifyError::ConstMismatch {
                expected: inner_expected,
                found: inner_found,
            } => Some((display(inner_expected), display(inner_found))),
            UnifyError::RecursiveType { .. } | UnifyError::TraitMismatch { .. } => None,
        };
        let mismatch = self.mismatch(&expected, &found, span);
        Err(match differing {
            Some((inner_expected, inner_found)) => mismatch.with_secondary_message(Some(format!(
                "expected `{inner_expected}`, provided `{inner_found}`"
            ))),
            None => mismatch,
        })
    }

    /// The error for `found`, the type of what is at `span`, not being `expected`.
    pub fn mismatch(&mut self, expected: &Type, found: &Type, span: &Span) -> Error {
        let expected = self.table.resolve(expected);
        let found = self.table.resolve(found);
        Error::new(
            ErrorId::TypeMismatch,
            span,
            format!(
                "type mismatch: expected `{}`, provided `{}`",
                display_type(&expected),
                display_type(&found)
            ),
            "type mismatch",
            Self::ERROR_LEVEL,
        )
    }

    /// If `error` is a closure not implementing one of the `Fn` traits because of what it
    /// is called with, the closure and the types of the parameters that were asked for.
    fn closure_signature_mismatch(
        &self,
        error: &FulfillmentError,
    ) -> Option<(ScopePath, Vec<Type>)> {
        if !matches!(error.kind, FulfillmentErrorKind::Unsatisfied) {
            return None;
        }
        let predicate = match self.table.resolve_predicate(&error.obligation.predicate) {
            Predicate::Trait(predicate) => predicate,
            Predicate::Projection(predicate) => predicate.trait_predicate(),
        };
        let Type::Closure(closure) = &predicate.self_type else {
            return None;
        };
        if !WELL_KNOWN
            .traits
            .all_fn_traits
            .contains(predicate.trait_.trait_().trait_path())
        {
            return None;
        }
        let Type::Tuple(expected) = predicate.trait_.params().first()?.as_type()? else {
            return None;
        };
        Some((
            closure.closure_scope_path().clone(),
            expected.fields().to_vec(),
        ))
    }

    /// The error for a closure that is used where one with parameters of the types
    /// `expected` is required.
    fn closure_signature_error(&self, closure: &ScopePath, expected: &[Type]) -> Option<Error> {
        let signature = self.closures.get(closure)?;
        let span = &self.closure_descriptor(closure)?.spans.arguments;
        let found: Vec<Type> = signature
            .arguments
            .iter()
            .map(|type_| self.table.resolve(type_))
            .collect();
        let count = |count: usize| {
            if count == 1 {
                "1 argument".to_owned()
            } else {
                format!("{count} arguments")
            }
        };
        let list = |types: &[Type]| {
            types
                .iter()
                .map(display_type)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let error = if expected.len() == found.len() {
            Error::new(
                ErrorId::TypeMismatch,
                span,
                format!(
                    "type mismatch in closure arguments: expected `|{}|`, found `|{}|`",
                    list(expected),
                    list(&found)
                ),
                "type mismatch",
                Self::ERROR_LEVEL,
            )
        } else {
            Error::new(
                ErrorId::InvalidNumberOfArguments,
                span,
                format!(
                    "closure is expected to take {}, but it takes {}",
                    count(expected.len()),
                    count(found.len())
                ),
                "invalid number of arguments",
                Self::ERROR_LEVEL,
            )
        };
        Some(error)
    }

    /// If `error` is about what an operator that is written in the source needs, or
    /// about a bound of the `impl` that was taken for it, what the operator needs.
    fn failed_operator(&self, error: &FulfillmentError) -> Option<TraitPredicate> {
        if !matches!(error.kind, FulfillmentErrorKind::Unsatisfied) {
            return None;
        }
        let ObligationCause::Operator {
            symbol: Some(_),
            needs,
            ..
        } = error.obligation.cause.root()
        else {
            return None;
        };
        let Predicate::Trait(mut needs) = self
            .table
            .resolve_predicate(&Predicate::Trait((**needs).clone()))
        else {
            return None;
        };
        let span = error.obligation.cause.span();
        let right = self
            .right_operands
            .iter()
            .find(|(operator_span, _)| operator_span.byte_range() == span.byte_range());
        // The trait says what the `impl` that was tried takes on the right. What is
        // shown is what is there.
        if let Some((_, right)) = right
            && needs.trait_.params().len() == 1
        {
            let right = self.table.resolve(right);
            needs.trait_ = TraitInstance::new(
                needs.trait_.trait_().clone(),
                vec![ParameterValue::Type(right)],
            );
        }
        Some(needs)
    }

    /// Whether an operator at `span` was found not to apply among the errors that were
    /// reported after the first `count`.
    pub fn operator_failed_after(&self, count: usize, span: &Span) -> bool {
        self.errors
            .iter()
            .skip(count)
            .any(|reported| match reported {
                Reported::Unfulfilled(error) => {
                    self.failed_operator(error).is_some()
                        && error.obligation.cause.span().byte_range() == span.byte_range()
                }
                Reported::Error(_) => false,
            })
    }

    fn fulfillment_error(&self, error: &FulfillmentError) -> Error {
        let cause = &error.obligation.cause;
        if let Some((closure, expected)) = self.closure_signature_mismatch(error) {
            if let Some(mut output) = self.closure_signature_error(&closure, &expected) {
                for (bound_span, note) in cause.bound_notes() {
                    output = output.with_detail(bound_span, note);
                }
                return output;
            }
        }
        let predicate = self.table.resolve_predicate(&error.obligation.predicate);
        let trait_predicate = match &predicate {
            Predicate::Trait(predicate) => predicate.clone(),
            Predicate::Projection(predicate) => predicate.trait_predicate(),
        };
        let is_operator = matches!(cause.root(), ObligationCause::Operator { .. });
        // The trait of an operator is not implemented when a bound of the only `impl`
        // there is does not hold, and that is said about the operator.
        let trait_predicate = match self.failed_operator(error) {
            Some(needs) => needs,
            None => trait_predicate,
        };
        let cause = if is_operator { cause.root() } else { cause };
        let mut output = match &error.kind {
            FulfillmentErrorKind::Unsatisfied => {
                if is_operator {
                    let not_implemented = format!(
                        "trait `{}` is not implemented for {}",
                        display(&trait_predicate.trait_),
                        display(&trait_predicate.self_type.description_for_error()),
                    );
                    match operator_message(cause, &trait_predicate) {
                        Some(message) => Error::new(
                            ErrorId::MissingOperatorTraitImplementation,
                            cause.span(),
                            message,
                            not_implemented,
                            Self::ERROR_LEVEL,
                        ),
                        None => Error::new(
                            ErrorId::MissingOperatorTraitImplementation,
                            cause.span(),
                            not_implemented,
                            "unsupported operator",
                            Self::ERROR_LEVEL,
                        ),
                    }
                } else if trait_predicate.trait_.trait_().trait_path() == &WELL_KNOWN.traits.sized {
                    Error::new(
                        ErrorId::TraitBoundNotSatisfied,
                        cause.span(),
                        format!(
                            "the size for values of type `{}` cannot be known at compilation time",
                            display(&trait_predicate.self_type)
                        ),
                        "doesn't have a size known at compile-time",
                        Self::ERROR_LEVEL,
                    )
                } else {
                    Error::new(
                        ErrorId::TraitBoundNotSatisfied,
                        cause.span(),
                        format!(
                            "the trait bound `{}` is not satisfied",
                            display(&trait_predicate)
                        ),
                        "trait bound not satisfied",
                        Self::ERROR_LEVEL,
                    )
                }
            }
            FulfillmentErrorKind::Mismatch(mismatch) => {
                let label = match &**mismatch {
                    UnifyError::Mismatch { expected, found } => format!(
                        "expected `{}`, found `{}`",
                        display_type(expected),
                        display_type(found)
                    ),
                    _ => "associated type mismatch".to_owned(),
                };
                Error::new(
                    ErrorId::TraitBoundNotSatisfied,
                    cause.span(),
                    format!("type mismatch resolving `{}`", display(&predicate)),
                    label,
                    Self::ERROR_LEVEL,
                )
            }
            FulfillmentErrorKind::Overflow => Error::new(
                ErrorId::TraitBoundNotSatisfied,
                cause.span(),
                format!(
                    "overflow evaluating the requirement `{}`",
                    display(&predicate)
                ),
                "trait bound not satisfied",
                Self::ERROR_LEVEL,
            ),
        };
        for (bound_span, note) in cause.bound_notes() {
            output = output.with_detail(bound_span, note);
        }
        if matches!(error.kind, FulfillmentErrorKind::Unsatisfied) && !is_operator {
            for (span, note) in self.near_miss_impls(&trait_predicate) {
                output = output.with_detail(&span, note);
            }
        }
        output
    }

    /// The `impl`s of the trait of `predicate` for its self type that are for other
    /// arguments of the trait than the ones asked for, as notes for the error that says
    /// that `predicate` does not hold.
    fn near_miss_impls(&self, predicate: &TraitPredicate) -> Vec<(Span, String)> {
        const MAX_SHOWN: usize = 3;
        if predicate.trait_.params().is_empty() || predicate.self_type.is_inference_variable() {
            return Vec::new();
        }
        // Whatever the arguments are.
        let mut factory = UnknownFactory::new();
        let any_arguments = predicate
            .trait_
            .params()
            .iter()
            .map(|value| match value {
                ParameterValue::Region(_) => ParameterValue::region(Region::Erased),
                ParameterValue::Type(_) => {
                    ParameterValue::Type(factory.create_unknown_type().into())
                }
                ParameterValue::Const(_) => {
                    ParameterValue::Const(factory.create_unknown_const().into())
                }
            })
            .collect();
        let goal = TraitPredicate {
            self_type: predicate.self_type.clone(),
            trait_: TraitInstance::new(predicate.trait_.trait_().clone(), any_arguments),
        };
        let Ok(candidates) = self.definitions.candidate_trait_impls(&goal) else {
            return Vec::new();
        };
        let mut notes = Vec::new();
        for candidate in candidates {
            let Some(syn_item) = candidate.syn_item() else {
                continue;
            };
            // An `impl` for every type is not about this type, and whether it applies
            // is up to its bounds.
            if candidate.self_type().is_parameter() {
                continue;
            }
            let mut matcher = Matcher::for_params(candidate.params());
            if !matcher.matches(&matcher.open(candidate.self_type()), &predicate.self_type) {
                continue;
            }
            let implemented = substitute_trait(&matcher.solution(), candidate.trait_instance());
            notes.push((
                syn_item.impl_token.span.clone(),
                format!(
                    "`{}` implements `{}`",
                    display_type(&predicate.self_type),
                    display(&implemented)
                ),
            ));
            if notes.len() == MAX_SHOWN {
                break;
            }
        }
        notes
    }

    /// Whether `error` says that a supertrait of a trait is not implemented where
    /// another error in `all` says so of the trait itself, for the same type and the same
    /// place in the code.
    fn is_implied_by_another(&self, error: &FulfillmentError, all: &[&FulfillmentError]) -> bool {
        let unsatisfied = |error: &FulfillmentError| {
            if !matches!(error.kind, FulfillmentErrorKind::Unsatisfied) {
                return None;
            }
            match self.table.resolve_predicate(&error.obligation.predicate) {
                Predicate::Trait(predicate) => Some(predicate),
                Predicate::Projection(_) => None,
            }
        };
        let Some(predicate) = unsatisfied(error) else {
            return false;
        };
        // The bound that asks for a supertrait is the one the trait declares.
        let Some(bound_span) = error.obligation.cause.bound_spans().last().copied() else {
            return false;
        };
        all.iter().any(|other| {
            let Some(other_predicate) = unsatisfied(other) else {
                return false;
            };
            other_predicate.self_type == predicate.self_type
                && other_predicate.trait_.trait_() != predicate.trait_.trait_()
                && other.obligation.cause.span().byte_range()
                    == error.obligation.cause.span().byte_range()
                && other_predicate
                    .trait_
                    .trait_()
                    .syn_item()
                    .supertraits
                    .iter()
                    .any(|supertrait| supertrait.span().byte_range() == bound_span.byte_range())
        })
    }
}

/// What is wrong when the trait of an operator that is written in the source is not
/// implemented, in the words of the operator: `predicate` is what does not hold.
fn operator_message(cause: &ObligationCause, predicate: &TraitPredicate) -> Option<String> {
    let ObligationCause::Operator {
        symbol: Some(symbol),
        unary,
        ..
    } = cause
    else {
        return None;
    };
    let left = display_type(&predicate.self_type);
    if *unary {
        return Some(format!(
            "cannot apply unary operator `{symbol}` to type `{left}`"
        ));
    }
    let right = match predicate.trait_.params().first() {
        Some(ParameterValue::Type(right)) => display_type(right),
        _ => return None,
    };
    Some(match *symbol {
        "+" => format!("cannot add `{right}` to `{left}`"),
        "-" => format!("cannot subtract `{right}` from `{left}`"),
        "*" => format!("cannot multiply `{left}` by `{right}`"),
        "/" => format!("cannot divide `{left}` by `{right}`"),
        "%" => format!("cannot calculate the remainder of `{left}` divided by `{right}`"),
        "==" | "!=" | "<" | "<=" | ">" | ">=" => {
            format!("can't compare `{left}` with `{right}`")
        }
        "&" | "|" | "^" | "<<" | ">>" => {
            format!("no implementation for `{left} {symbol} {right}`")
        }
        _ => format!(
            "binary assignment operation `{symbol}` cannot be applied to types `{left}` and `{right}`"
        ),
    })
}

/// `type_` as an error message shows it: what is not known is written `_`, and the type of
/// an unsuffixed literal that nothing has settled is `{integer}` or `{float}`.
pub fn display_type(type_: &Type) -> String {
    display(type_)
}

/// [`display_type`] for anything that is written with types in it.
pub fn display(value: &impl std::fmt::Display) -> String {
    let text = value.to_string();
    let mut output = String::with_capacity(text.len());
    let mut rest = text.as_str();
    // An inference variable is written `_unknown12_`, `_integer_` or `_float_`.
    while let Some(start) = rest.find('_') {
        let (before, candidate) = rest.split_at(start);
        output.push_str(before);
        let replacement = [("_integer_", "{integer}"), ("_float_", "{float}")]
            .into_iter()
            .find(|(pattern, _)| candidate.starts_with(pattern))
            .map(|(pattern, replacement)| (pattern.len(), replacement))
            .or_else(|| {
                let digits = candidate.strip_prefix("_unknown")?;
                let count = digits.chars().take_while(char::is_ascii_digit).count();
                digits[count..]
                    .starts_with('_')
                    .then_some(("_unknown".len() + count + 1, "_"))
            });
        match replacement {
            Some((length, replacement)) => {
                output.push_str(replacement);
                rest = &candidate[length..];
            }
            None => {
                output.push('_');
                rest = &candidate[1..];
            }
        }
    }
    output.push_str(rest);
    output
}
