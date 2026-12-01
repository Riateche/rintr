use {
    crate::{
        Error, ErrorId, ErrorLevel, Result, ScopePath,
        definitions::{ParamMapping, ParameterValue, Parameters},
        error::ErrorDetail,
        infer::{
            FulfillmentContext, FulfillmentError, FulfillmentErrorKind, InferTable, Obligation,
            ObligationCause, PackagesOracle, Predicate, SelectionContext, UnifyError, VarOrigin,
        },
        packages::Definitions,
        type_::Type,
        type_check::{
            BindingFrames, LocalId,
            check::coerce::CoerceMany,
            context::{AnalysisContext, BreakTarget, Closure, MAX_STRENGTH},
            label::Label,
            resolver::AnalysisInput,
        },
        well_known::WELL_KNOWN,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::mem,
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

/// What the helpers of the fixpoint loop need to be handed in an [`AnalysisContext`]. The
/// checker has no use for any of it, and it goes away with the loop.
pub(super) struct LegacyState {
    pub binding_frames: BindingFrames,
    pub break_targets: Vec<BreakTarget>,
    pub current_type_substitutions: ParamMapping,
    pub new_type_substitutions: ParamMapping,
    pub details: Vec<ErrorDetail>,
    pub closures: IndexMap<ScopePath, Closure>,
    pub generated_scopes: u32,
    pub had_progress: bool,
}

impl LegacyState {
    pub fn new() -> Self {
        Self {
            binding_frames: BindingFrames::new(),
            break_targets: Vec::new(),
            current_type_substitutions: ParamMapping::new(),
            new_type_substitutions: ParamMapping::new(),
            details: Vec::new(),
            closures: IndexMap::new(),
            generated_scopes: 0,
            had_progress: false,
        }
    }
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
    /// The loops and labeled blocks around the code being checked, innermost last.
    pub break_targets: Vec<BreakScope>,
    pub deferred_casts: Vec<DeferredCast>,
    /// The closures that were checked so far.
    pub closures: IndexMap<ScopePath, ClosureSignature>,
    /// How many closures the code being checked is nested in.
    pub closure_depth: usize,
    /// Where the operator is whose call is being checked, for the obligation that says
    /// its trait is implemented.
    pub operator: Option<Span>,
    /// Set when the body turned out to contain something this checker does not handle
    /// yet. Once it is set, the errors that follow mean nothing.
    not_migrated: Option<&'static str>,
    errors: Vec<Reported>,
    pub(super) legacy: LegacyState,
}

impl<'a> Checker<'a> {
    pub(super) fn new(
        definitions: Definitions<'a>,
        input: &'a AnalysisInput,
        all_params: &'a Parameters,
        table: InferTable,
        locals: IndexMap<LocalId, Type>,
        legacy: LegacyState,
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
            break_targets: Vec::new(),
            deferred_casts: Vec::new(),
            closures: IndexMap::new(),
            closure_depth: 0,
            operator: None,
            not_migrated: None,
            errors: Vec::new(),
            legacy,
        }
    }

    pub const ERROR_LEVEL: ErrorLevel = ErrorLevel::Detailed;

    /// Give up on the body: it contains `construct`, which this checker does not handle
    /// yet. The error this returns only serves to leave the checker, and is never shown.
    pub fn not_migrated<T>(&mut self, construct: &'static str) -> Result<T> {
        self.not_migrated.get_or_insert(construct);
        Err(Error::new_spanless(
            ErrorId::Internal,
            format!("the new type checker does not support {construct} yet"),
            ErrorLevel::Minimal,
        ))
    }

    /// The construct that made the checker give up, if it did.
    pub fn gave_up_on(&self) -> Option<&'static str> {
        self.not_migrated
    }

    /// Record an error in the body and go on checking.
    pub fn report(&mut self, error: Error) {
        self.errors.push(Reported::Error(error));
    }

    pub fn has_errors(&self) -> bool {
        !self.errors.is_empty()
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
            matches!(error.obligation.cause, ObligationCause::Operator { .. })
        };
        let by_operators: Vec<_> = reported
            .iter()
            .filter_map(|reported| match reported {
                Reported::Unfulfilled(error) if is_operator(error) => Some(subject(self, error)),
                _ => None,
            })
            .collect();
        let mut seen = Vec::new();
        let mut errors = Vec::new();
        for reported in reported {
            match reported {
                Reported::Error(error) => errors.push(error),
                Reported::Unfulfilled(error) => {
                    let key = key(self, &error);
                    if seen.contains(&key)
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

    /// An [`AnalysisContext`] for a helper of the fixpoint loop that is still in use.
    ///
    /// It is set up as the last round of the loop is, the one in which nothing waits for a
    /// later round any more.
    pub fn legacy(&mut self) -> AnalysisContext<'_> {
        AnalysisContext {
            definitions: self.definitions,
            syn_repr: &self.input.syn_repr,
            type_: &self.input.type_,
            all_params: self.all_params,
            knowns: &self.input.knowns,
            binding_frames: &mut self.legacy.binding_frames,
            closure_return_type: None,
            break_targets: &mut self.legacy.break_targets,
            break_target_min_index: 0,
            strength: MAX_STRENGTH,
            had_progress: &mut self.legacy.had_progress,
            defer_numeric_fallback: false,
            unknown_factory: self.table.factory(),
            current_type_substitutions: &mut self.legacy.current_type_substitutions,
            new_type_substitutions: &mut self.legacy.new_type_substitutions,
            details: &mut self.legacy.details,
            locals: &mut self.locals,
            closures: &mut self.legacy.closures,
            pop_frame_on_drop: false,
            pop_break_target_on_drop: false,
            ensure_full_resolution: false,
            error_level: Self::ERROR_LEVEL,
            scope_path: self.scope_path.clone(),
            generated_scopes: &mut self.legacy.generated_scopes,
        }
    }

    /// What the tree builder recorded about the closure at `scope_path`: the types that
    /// are written on it, and a variable for each that is not.
    pub fn closure_descriptor(&self, scope_path: &ScopePath) -> Option<&Closure> {
        self.legacy.closures.get(scope_path)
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
        let type_ = self.table.replace_placeholders(type_, origin);
        self.table.adopt(&type_, origin);
        self.normalize(&type_, span)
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
        if self.try_unify(expected, found) {
            return Ok(());
        }
        Err(self.mismatch(expected, found, span))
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

    fn fulfillment_error(&self, error: &FulfillmentError) -> Error {
        let cause = &error.obligation.cause;
        if let Some((closure, expected)) = self.closure_signature_mismatch(error) {
            if let Some(mut output) = self.closure_signature_error(&closure, &expected) {
                for bound_span in cause.bound_spans() {
                    output = output.with_detail(bound_span, "required by this bound");
                }
                return output;
            }
        }
        let predicate = self.table.resolve_predicate(&error.obligation.predicate);
        let trait_predicate = match &predicate {
            Predicate::Trait(predicate) => predicate.clone(),
            Predicate::Projection(predicate) => predicate.trait_predicate(),
        };
        let is_operator = matches!(cause, ObligationCause::Operator { .. });
        let mut output = match &error.kind {
            FulfillmentErrorKind::Unsatisfied => {
                if is_operator {
                    Error::new(
                        ErrorId::MissingOperatorTraitImplementation,
                        cause.span(),
                        format!(
                            "trait `{}` is not implemented for {}",
                            display(&trait_predicate.trait_),
                            display(&trait_predicate.self_type.description_for_error()),
                        ),
                        "unsupported operator",
                        Self::ERROR_LEVEL,
                    )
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
        for bound_span in cause.bound_spans() {
            output = output.with_detail(bound_span, "required by this bound");
        }
        output
    }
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
