//! The rules of the [single-pass checker](crate::type_check::check) for the constructs
//! that end up as a call of a method: method calls, operators, `*` and indexing.
//!
//! An operator is the call of a method of its trait, and is checked as that call:
//! `a + b` is `Add::add(a, b)`, with the type of `a` for `Self` and a variable for `Rhs`.
//! Which `impl` it is follows from the obligation `Self: Add<Rhs>` like for any other use
//! of a trait method.
//!
//! `*a` and `a[i]` are places, and whether they go through `Deref` and `Index` or through
//! `DerefMut` and `IndexMut` depends on how the place is used, which code that comes later
//! can still change: `a[i].push(1)` borrows `a[i]` mutably only once `push` is found. So
//! these two only get their type when they are checked, and are bound to a method when the
//! whole body has been checked.

use {
    super::{
        ExpressionKind,
        call::CallExpression,
        deref::{MAX_AUTODEREF_STEPS, deref_place, unsize_place},
        unary::UnaryExpression,
    },
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result, bail,
        definitions::{MethodDefinition, TraitInstance, TraitPath},
        error::{VecErrorDetailExt, WithErrSpan},
        infer::{
            FulfillmentContext, Obligation, ObligationCause, Predicate, SelectionContext,
            TraitPredicate,
        },
        operators::{OperandMode, binary_op_to_trait, unary_op_to_trait},
        packages::{find_matching_method, find_matching_trait_method},
        type_::{NumericType, RefType, Type, UnresolvedAssociatedType},
        type_check::{
            check::{Checker, CoercionSite, Expectation, OperatorUse, display, display_type},
            expression::Expression,
        },
        well_known::WELL_KNOWN,
    },
    proc_macro2::Span,
    std::iter::once,
    syn::{BinOp, Ident, UnOp, spanned::Spanned},
};

/// Every type an unsuffixed integer literal could turn out to have, the default first.
const INTEGER_TYPES: &[Type] = &[
    Type::I32,
    Type::I8,
    Type::I16,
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

/// Every type an unsuffixed float literal could turn out to have, the default first.
const FLOAT_TYPES: &[Type] = &[Type::F64, Type::F16, Type::F32, Type::F128];

/// The operator at `span`, which stands for a call that is not written as an operator
/// of its own: a `*` that goes through `Deref` or an index.
fn implicit(span: &Span) -> OperatorUse {
    OperatorUse {
        span: span.clone(),
        symbol: None,
        unary: false,
    }
}

fn binary_op_symbol(op: &BinOp) -> &'static str {
    match op {
        BinOp::Add(_) => "+",
        BinOp::Sub(_) => "-",
        BinOp::Mul(_) => "*",
        BinOp::Div(_) => "/",
        BinOp::Rem(_) => "%",
        BinOp::And(_) => "&&",
        BinOp::Or(_) => "||",
        BinOp::BitXor(_) => "^",
        BinOp::BitAnd(_) => "&",
        BinOp::BitOr(_) => "|",
        BinOp::Shl(_) => "<<",
        BinOp::Shr(_) => ">>",
        BinOp::Eq(_) => "==",
        BinOp::Lt(_) => "<",
        BinOp::Le(_) => "<=",
        BinOp::Ne(_) => "!=",
        BinOp::Ge(_) => ">=",
        BinOp::Gt(_) => ">",
        BinOp::AddAssign(_) => "+=",
        BinOp::SubAssign(_) => "-=",
        BinOp::MulAssign(_) => "*=",
        BinOp::DivAssign(_) => "/=",
        BinOp::RemAssign(_) => "%=",
        BinOp::BitXorAssign(_) => "^=",
        BinOp::BitAndAssign(_) => "&=",
        BinOp::BitOrAssign(_) => "|=",
        BinOp::ShlAssign(_) => "<<=",
        BinOp::ShrAssign(_) => ">>=",
        _ => "?",
    }
}

/// What the operands of a binary operator have to do with one another when both are of
/// types the language itself has the operator for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BuiltinBinary {
    /// `+ - * / %`: requires two numbers of one type, returns the same type.
    Math,
    /// `^ & |`: requires two numbers of one type or two bools, returns the same type.
    Bitwise,
    /// `<< >>`: requires two integers of any types, returns the type of the left operand.
    Shift,
    /// `== < ...`: requires two values of one type.
    Comparison,
}

fn builtin_binary(op: &BinOp) -> Option<BuiltinBinary> {
    Some(match op {
        BinOp::Add(_)
        | BinOp::Sub(_)
        | BinOp::Mul(_)
        | BinOp::Div(_)
        | BinOp::Rem(_)
        | BinOp::AddAssign(_)
        | BinOp::SubAssign(_)
        | BinOp::MulAssign(_)
        | BinOp::DivAssign(_)
        | BinOp::RemAssign(_) => BuiltinBinary::Math,
        BinOp::BitXor(_)
        | BinOp::BitAnd(_)
        | BinOp::BitOr(_)
        | BinOp::BitXorAssign(_)
        | BinOp::BitAndAssign(_)
        | BinOp::BitOrAssign(_) => BuiltinBinary::Bitwise,
        BinOp::Shl(_) | BinOp::Shr(_) | BinOp::ShlAssign(_) | BinOp::ShrAssign(_) => {
            BuiltinBinary::Shift
        }
        BinOp::Eq(_) | BinOp::Ne(_) | BinOp::Lt(_) | BinOp::Le(_) | BinOp::Ge(_) | BinOp::Gt(_) => {
            BuiltinBinary::Comparison
        }
        _ => return None,
    })
}

fn is_integer(type_: &Type) -> bool {
    type_
        .as_numeric()
        .is_some_and(|numeric| numeric.is_known_integer() || numeric.is_unknown_integer())
}

fn is_float(type_: &Type) -> bool {
    type_
        .as_numeric()
        .is_some_and(|numeric| numeric.is_known_float() || numeric.is_unknown_float())
}

fn is_scalar(type_: &Type) -> bool {
    is_integer(type_)
        || is_float(type_)
        || type_ == &Type::BOOL
        || matches!(type_.as_numeric(), Some(NumericType::Char))
}

/// One step of looking through a type for something: a method, a field, an `Index` impl.
#[derive(Debug, Clone)]
pub(super) struct AutoderefStep {
    /// Whether the step sees an array as a slice instead of dereferencing.
    unsize: bool,
    /// The type the step arrives at.
    target: Type,
}

impl AutoderefStep {
    pub(super) fn target(&self) -> &Type {
        &self.target
    }
}

impl Checker<'_> {
    fn well_known_trait(&self, path: &TraitPath, arguments: Vec<Type>) -> Result<TraitInstance> {
        Ok(TraitInstance::new(
            self.definitions.item_graph.trait_item(path)?.clone(),
            arguments.into_iter().map(Into::into).collect(),
        ))
    }

    /// The method `name` as the trait at `path` declares it. Which `impl` a call of it goes
    /// to is left to inference.
    fn trait_method(&self, path: &TraitPath, name: &str, span: &Span) -> Result<MethodDefinition> {
        let trait_ = self
            .definitions
            .item_graph
            .trait_item(path)?
            .definition(self.definitions, Self::ERROR_LEVEL)?;
        Ok(trait_
            .item(&Ident::new(name, span.clone()))?
            .as_method()
            .with_context(Self::ERROR_LEVEL, || {
                format!("`{path}::{name}` must be a method")
            })?
            .clone())
    }

    /// Build the call `Trait::name(arguments)` and check it. The first `prechecked`
    /// arguments were checked already. Returns the call and its type.
    #[allow(clippy::too_many_arguments)]
    fn trait_method_call(
        &mut self,
        path: &TraitPath,
        name: &str,
        arguments: Vec<Expression>,
        prechecked: usize,
        span: &Span,
        operator: OperatorUse,
    ) -> Result<(CallExpression, Type)> {
        let operation_span = &operator.span.clone();
        let method = self.trait_method(path, name, operation_span)?;
        self.operator = Some(operator);
        let mut call = CallExpression::from_method(
            &method,
            arguments,
            span,
            operation_span,
            span,
            false,
            None,
            &mut self.analysis(),
        )?;
        let type_ = self.check_call_with(&mut call, prechecked, &Expectation::None, span);
        self.operator = None;
        Ok((call, type_?))
    }

    /// Whether `self_type: trait_` can hold as far as the types are known. Nothing is
    /// inferred from the answer.
    fn may_hold(&mut self, self_type: &Type, trait_: &TraitInstance, span: &Span) -> Result<bool> {
        let goal = TraitPredicate {
            self_type: self.table.resolve(self_type),
            trait_: trait_.clone(),
        };
        let cause = ObligationCause::Expression { span: span.clone() };
        // What the `impl` that applies requires is looked at as well: an array can be
        // indexed by what a slice can be indexed by.
        let snapshot = self.table.snapshot();
        let mut fulfillment = FulfillmentContext::new();
        fulfillment.register(Obligation::new(Predicate::Trait(goal), cause, 0));
        let mut selection = SelectionContext::new(&mut self.table, &self.oracle);
        let errors = fulfillment.process(&mut selection);
        self.table.rollback_to(snapshot);
        Ok(errors?.is_empty())
    }

    /// What `*value` is for a `value` of type `type_` that implements `Deref`. `None` when
    /// it does not.
    fn overloaded_deref_target(&mut self, type_: &Type, span: &Span) -> Result<Option<Type>> {
        let deref = self.well_known_trait(&WELL_KNOWN.traits.deref, Vec::new())?;
        if !self.may_hold(type_, &deref, span)? {
            return Ok(None);
        }
        let target = UnresolvedAssociatedType::new(
            self.table.resolve(type_),
            deref,
            Ident::new("Target", span.clone()),
        );
        Ok(Some(self.normalize(&target.into(), span)))
    }

    /// The next type to look at after `current`, whose outermost layer is known, when
    /// looking through a type for `needed_by`.
    pub(super) fn autoderef_step(
        &mut self,
        current: &Type,
        span: &Span,
        needed_by: &str,
    ) -> Result<Option<AutoderefStep>> {
        let (unsize, target) = match current {
            Type::Ref(reference) => (false, reference.target().clone()),
            Type::Array(array) => (true, Type::new_slice(array.item().clone())),
            _ => match current.box_target() {
                Some(target) => (false, target.clone()),
                None => match self.overloaded_deref_target(current, span)? {
                    Some(target) => (false, target),
                    None => return Ok(None),
                },
            },
        };
        let target = self.structurally_resolve(&target, span, needed_by)?;
        Ok(Some(AutoderefStep {
            unsize,
            target: self.table.resolve(&target),
        }))
    }

    /// Coerce the reference `expr`, of the type `found_ref`, to `target_ref` by looking
    /// through what it refers to until that fits: `&&T` to `&T`, `&Vec<T>` to `&[T]`.
    /// Returns whether it does at some point.
    ///
    /// The result is written as `&**expr`, with one `*` per step.
    pub fn coerce_through_deref(
        &mut self,
        expr: &mut Expression,
        found_ref: &RefType,
        target_ref: &RefType,
    ) -> Result<bool> {
        let span = expr.span.clone();
        let mutable = target_ref.is_mutable();
        let mut current = self.resolve_if_possible(found_ref.target())?;
        let mut steps = Vec::<AutoderefStep>::new();
        loop {
            let step = match &current {
                // What a reference refers to is compared with what is needed whether or
                // not anything is known about it.
                Type::Ref(reference) => {
                    let target = self.resolve_if_possible(reference.target())?;
                    AutoderefStep {
                        unsize: false,
                        target: self.table.resolve(&target),
                    }
                }
                Type::Unknown(_) => return Ok(false),
                _ => match self.autoderef_step(&current, &span, "a coercion")? {
                    Some(step) => step,
                    None => return Ok(false),
                },
            };
            current = step.target.clone();
            steps.push(step);
            if self.try_unify(target_ref.target(), &current) {
                break;
            }
            if steps.len() >= MAX_AUTODEREF_STEPS {
                return Ok(false);
            }
        }
        let referent = AutoderefStep {
            unsize: false,
            target: self.table.resolve(found_ref.target()),
        };
        let mut place = self.apply_autoderef_step(expr.clone(), &referent, mutable, &span);
        for step in &steps {
            place = self.apply_autoderef_step(place, step, mutable, &span);
        }
        *expr = Expression::new_reference(place, mutable);
        Ok(true)
    }

    /// `base` after `step`. A dereference is written as a `*` whatever it goes through:
    /// the ones that go through `Deref` are bound when the body has been checked.
    pub(super) fn apply_autoderef_step(
        &self,
        base: Expression,
        step: &AutoderefStep,
        is_mutable_place: bool,
        span: &Span,
    ) -> Expression {
        if step.unsize {
            unsize_place(base, step.target.clone(), is_mutable_place)
        } else {
            deref_place(base, step.target.clone(), is_mutable_place, span)
        }
    }

    /// The method `name` of a value of type `type_`, as the lookup of the packages finds
    /// it.
    fn find_method(&mut self, type_: &Type, name: &Ident) -> Result<MethodDefinition> {
        let analysis = self.analysis();
        find_matching_method(
            analysis.definitions,
            &analysis.scope_path,
            type_,
            name,
            analysis.knowns,
            analysis.unknown_factory,
            analysis.error_level,
        )
    }

    /// The method `name` of a number whose type, `variable`, is not settled yet, taken by
    /// value or through the reference `autoref` says. `lookup_type` is the variable behind
    /// that reference.
    ///
    /// Only a method of a trait can be called on such a number: the call then goes to
    /// whichever numeric type the rest of the body, or the default, picks. What the
    /// numeric types have of their own is not looked at, since it would take the type to
    /// say which of them it is. So the method is looked for among the trait methods of
    /// each type the number could have. The outer error is the one to report; the inner
    /// one says that this step has no such method.
    fn find_method_of_number(
        &mut self,
        variable: &Type,
        lookup_type: &Type,
        autoref: Option<bool>,
        name: &Ident,
    ) -> Result<Result<MethodDefinition>> {
        let candidates: &[Type] = match variable {
            Type::Numeric(NumericType::UnknownInteger(_)) => INTEGER_TYPES,
            Type::Numeric(NumericType::UnknownFloat(_)) => FLOAT_TYPES,
            _ => return Ok(self.find_method(lookup_type, name)),
        };
        let mut found = Vec::<(TraitPath, MethodDefinition)>::new();
        let mut not_found = None;
        for candidate in candidates {
            let type_ = match autoref {
                None => candidate.clone(),
                Some(is_mutable) => RefType::new(candidate.clone(), is_mutable).into(),
            };
            let analysis = self.analysis();
            let method = find_matching_trait_method(
                analysis.definitions,
                &analysis.scope_path,
                &type_,
                name,
                analysis.knowns,
                analysis.unknown_factory,
                ErrorLevel::Minimal,
            );
            drop(analysis);
            let method = match method {
                Ok(method) => method,
                Err(error) => {
                    not_found.get_or_insert(error);
                    continue;
                }
            };
            let trait_path = method
                .as_function()
                .trait_instance()
                .context(Self::ERROR_LEVEL, "method of a trait without the trait")?
                .trait_()
                .trait_path()
                .clone();
            if found.iter().all(|(other, _)| *other != trait_path) {
                found.push((trait_path, method));
            }
        }
        if found.len() > 1 {
            let mut error = Error::new(
                ErrorId::AmbiguousAssociatedItem,
                name,
                "multiple items with the same name are available",
                "ambiguous name",
                Self::ERROR_LEVEL,
            );
            for (_, method) in &found {
                error = error.with_detail(method.ident(), "possible item here");
            }
            bail!(error);
        }
        match (found.pop(), not_found) {
            (Some((_, method)), _) => Ok(Ok(method)),
            // What is wrong is said about the variable and not about one of the types it
            // could be. That lookup is less exact, and what it finds does not count.
            (None, Some(not_found)) => Ok(Err(self
                .find_method(lookup_type, name)
                .err()
                .unwrap_or(not_found))),
            (None, None) => bail!(Self::ERROR_LEVEL, "no type for a numeric variable"),
        }
    }

    /// A method call: the method is looked for on the type of the receiver, on references
    /// to it, and then on what it dereferences to. What is found is called like a function,
    /// with the receiver, adjusted to what the method takes, as the first argument.
    pub(super) fn check_method_call(
        &mut self,
        expr: &mut Expression,
        expected: &Expectation,
    ) -> Result<Type> {
        let span = expr.span.clone();
        let ExpressionKind::MethodCall(e) = &mut expr.kind else {
            bail!(Self::ERROR_LEVEL, "expected a method call");
        };
        let receiver_span = e.receiver.span.clone();
        let needed_by = "a method call";
        let receiver_type = self.check_expr(&mut e.receiver, &Expectation::None)?;
        let receiver_type = self.structurally_resolve(&receiver_type, &receiver_span, needed_by)?;
        // Which method it is can depend on more than the outermost layer of the type.
        self.process_obligations()?;
        let mut current = self.table.resolve(&receiver_type);

        let mut steps = Vec::<AutoderefStep>::new();
        let mut error_details = Vec::new();
        let mut reported_error = false;
        let found = 'probe: loop {
            // A method that takes `self` is only reached through a dereference by copying
            // the value out.
            let by_value =
                steps.is_empty() || self.definitions.is_copy(&current, &self.input.knowns);
            if !by_value
                && !current.is_inference_variable()
                && self.find_method(&current, &e.method).is_ok()
            {
                bail!(Error::new(
                    ErrorId::MoveFailed,
                    &e.method,
                    format!(
                        "cannot move out of a value of type `{}` to call method `{}`",
                        display_type(&current),
                        e.method
                    ),
                    "the method takes `self`, and the value is behind a dereference",
                    Self::ERROR_LEVEL,
                ));
            }
            let autorefs = by_value
                .then_some(None)
                .into_iter()
                .chain([Some(false), Some(true)]);
            for autoref in autorefs {
                let candidate_type = match autoref {
                    None => current.clone(),
                    Some(is_mutable) => RefType::new(current.clone(), is_mutable).into(),
                };
                // The lookup decides which method it is, and what the method requires is
                // checked once it is known. The lookup cannot tell what a closure of this
                // body implements, so it is not shown any, except as the receiver itself.
                let lookup_type = match &candidate_type {
                    Type::Ref(reference) => RefType::new(
                        self.table.erase_inner_closures(reference.target()),
                        reference.is_mutable(),
                    )
                    .into(),
                    _ => self.table.erase_inner_closures(&candidate_type),
                };
                let method = if current.is_inference_variable() {
                    self.find_method_of_number(&current, &lookup_type, autoref, &e.method)?
                } else {
                    self.find_method(&lookup_type, &e.method)
                };
                match method {
                    Ok(method) => break 'probe Some((autoref, candidate_type, method)),
                    Err(error) => {
                        // More than one method of this name applies here, and looking
                        // further would only hide that.
                        if error.id() == ErrorId::AmbiguousAssociatedItem {
                            bail!(error);
                        }
                        if reported_error {
                            // The same "no such item" is not said once per step.
                            error_details.add_details_filtering_first(
                                Self::ERROR_LEVEL,
                                &error,
                                ErrorId::AssociatedItemNotFound,
                            );
                        } else {
                            error_details.extend_from_slice(error.details());
                            reported_error = true;
                        }
                    }
                }
            }
            if steps.len() >= MAX_AUTODEREF_STEPS {
                break None;
            }
            match self.autoderef_step(&current, &receiver_span, needed_by)? {
                Some(step) => {
                    current = step.target.clone();
                    steps.push(step);
                }
                None => break None,
            }
        };
        let Some((autoref, adjusted_type, method)) = found else {
            let receiver_type = self.table.resolve(&receiver_type);
            if let Type::Numeric(numeric) = &receiver_type
                && numeric.is_unknown()
            {
                // No trait in scope has the method for a number, and what the numeric
                // types have of their own depends on which of them this is.
                let default = if numeric.is_unknown_integer() {
                    &INTEGER_TYPES[0]
                } else {
                    &FLOAT_TYPES[0]
                };
                bail!(Error::new(
                    ErrorId::CannotInferType,
                    &e.method,
                    format!(
                        "can't call method `{}` on ambiguous numeric type `{}`",
                        e.method,
                        display_type(&receiver_type)
                    ),
                    format!(
                        "you must specify a concrete type for this numeric value, like `{default}`"
                    ),
                    Self::ERROR_LEVEL,
                ));
            }
            return Err(Error::from_details(error_details));
        };

        // Handing the method a `&mut` writes through the receiver, so a dereference on the
        // way to it has to be a mutable one.
        let mutable = autoref == Some(true);
        let mut receiver = (*e.receiver).clone();
        if mutable {
            receiver.mark_mutable_place();
        }
        for step in &steps {
            receiver = self.apply_autoderef_step(receiver, step, mutable, &receiver_span);
        }
        if let Some(is_mutable) = autoref {
            receiver = Expression::new_two_phase_reference(receiver, is_mutable);
        }

        let method_ident = e.method.clone();
        // The lookup hands back a method of a trait as it is for the type it looked at.
        // Only which method it is is taken from that: the method is called as the trait
        // declares it, and the `impl` the call goes to is left to inference, which knows
        // more about the types than the lookup does.
        let method = match method.as_function().trait_instance() {
            Some(trait_) => self.trait_method(
                trait_.trait_().trait_path(),
                &method_ident.to_string(),
                method_ident.span(),
            )?,
            None => method,
        };
        let mut analysis = self.analysis();
        let mapping =
            analysis.insert_unknowns_mapping(method.as_function().impl_or_trait_params().context(
                Self::ERROR_LEVEL,
                "missing impl or trait generics for method",
            )?);
        let mut method = method
            .substitute_params(analysis.substitution(&mapping))
            .or_err_span(method_ident.span())?;
        if let Some(turbofish) = &e.turbofish {
            // `::<>`, or a turbofish with only lifetimes in it, says nothing.
            let has_arguments = turbofish.args.iter().any(|argument| {
                matches!(
                    argument,
                    syn::GenericArgument::Type(_) | syn::GenericArgument::Const(_)
                )
            });
            if has_arguments {
                let mapping = e.explicit_param_mapping(&method, turbofish, &mut analysis)?;
                method = method
                    .substitute_params(analysis.substitution(&mapping))
                    .or_err_span(method_ident.span())?;
            }
        }
        let method_receiver_type = method
            .receiver_type()
            .context(Self::ERROR_LEVEL, "missing receiver type")?
            .clone();
        let mut call = CallExpression::from_method(
            &method,
            once(receiver).chain(e.arguments.iter().cloned()).collect(),
            &span,
            &method_ident.span().clone(),
            &span,
            true,
            Some(&method_ident),
            &mut analysis,
        )?;
        drop(analysis);

        // The call is checked like any other. That is also what takes the variables the
        // method was instantiated with into the table, so it comes before anything is said
        // about them.
        let callee = self.check_expr(&mut call.callable, &Expectation::None)?;
        let method_receiver_type = self.normalize(&method_receiver_type, &receiver_span);
        let result = self.unify(&method_receiver_type, &adjusted_type, &receiver_span);
        self.report_error(result);
        let type_ = self.check_call_arguments(&mut call, &callee, 1, expected, &span)?;
        expr.kind = call.into();
        Ok(type_)
    }

    /// `a + b`, `a == b`, `a += b`: the call of the method of the operator's trait. `&&`
    /// and `||` are not overloadable and take two `bool`s.
    pub(super) fn check_binary(&mut self, expr: &mut Expression) -> Result<Type> {
        let span = expr.span.clone();
        let ExpressionKind::Binary(e) = &mut expr.kind else {
            bail!(Self::ERROR_LEVEL, "expected a binary operator");
        };
        if matches!(e.op, BinOp::And(_) | BinOp::Or(_)) {
            self.check_has_type(&mut e.left, &Type::BOOL)?;
            // The right operand is not always evaluated.
            let diverges = self.diverges;
            self.check_has_type(&mut e.right, &Type::BOOL)?;
            self.diverges = diverges;
            return Ok(Type::BOOL);
        }
        let (trait_path, method_name, operand_mode) = binary_op_to_trait(&e.op, Self::ERROR_LEVEL)?;
        let op = e.op.clone();
        let operation_span = e.op.span().into_owned();
        let left_type = self.check_expr(&mut e.left, &Expectation::None)?;
        let errors_before = self.error_count();
        let failed_span = operation_span.clone();
        let left = (*e.left).clone();
        let right = (*e.right).clone();
        let arguments = match operand_mode {
            OperandMode::ByValue => vec![left, right],
            OperandMode::ByRef => vec![
                Expression::new_reference(left, false),
                Expression::new_reference(right, false),
            ],
            // The place is handed over by `&mut`, which is what the tree was built for:
            // the left operand is marked as a place that is written through.
            OperandMode::AssignInPlace => {
                vec![Expression::new_two_phase_reference(left, true), right]
            }
        };
        let (call, output) = self.trait_method_call(
            trait_path,
            method_name,
            arguments,
            1,
            &span,
            OperatorUse {
                span: operation_span.clone(),
                symbol: Some(binary_op_symbol(&op)),
                unary: false,
            },
        )?;
        let right_type = match (operand_mode, call.arguments.get(1)) {
            (OperandMode::ByRef, Some(right)) => match &right.kind {
                ExpressionKind::Reference(reference) => reference.base.type_.clone(),
                _ => right.type_.clone(),
            },
            (_, Some(right)) => right.type_.clone(),
            (_, None) => bail!(Self::ERROR_LEVEL, "missing operand of a binary operator"),
        };
        expr.kind = call.into();
        self.right_operands
            .push((failed_span.clone(), right_type.clone()));
        let is_assignment = operand_mode == OperandMode::AssignInPlace;
        let result = self.enforce_builtin_binary(
            &op,
            &left_type,
            &right_type,
            &output,
            is_assignment,
            &span,
        );
        // What the call of the operator's method said about the right operand is better
        // said in terms of the operator: by the builtin rule here, or by the error about
        // the operator's trait.
        self.process_obligations()?;
        if result.is_err() || self.operator_failed_after(errors_before, &failed_span) {
            self.retract_mismatches_after(errors_before);
        }
        self.report_error(result);
        Ok(output)
    }

    /// Where both operands are of types the language has the operator for, the operator is
    /// the builtin one, and that says more than the `impl`s do: `1 + x` with `x: u64` is an
    /// addition of two `u64`, though an unsuffixed `1` could go with any `impl Add<u64>`.
    fn enforce_builtin_binary(
        &mut self,
        op: &BinOp,
        left: &Type,
        right: &Type,
        output: &Type,
        is_assignment: bool,
        span: &Span,
    ) -> Result<()> {
        let Some(builtin) = builtin_binary(op) else {
            return Ok(());
        };
        let peel = |this: &mut Self, type_: &Type| {
            let type_ = this.table.shallow_resolve(type_);
            match &type_ {
                Type::Ref(reference) => this.table.shallow_resolve(reference.target()),
                _ => type_,
            }
        };
        let left = peel(self, left);
        let right = peel(self, right);
        let both = |test: fn(&Type) -> bool| test(&left) && test(&right);
        match builtin {
            BuiltinBinary::Math => {
                if both(is_integer) || both(is_float) {
                    self.unify(&left, &right, span)?;
                    if !is_assignment {
                        self.unify(output, &left, span)?;
                    }
                }
            }
            BuiltinBinary::Bitwise => {
                if both(is_integer) || both(|type_| type_ == &Type::BOOL) {
                    self.unify(&left, &right, span)?;
                    if !is_assignment {
                        self.unify(output, &left, span)?;
                    }
                }
            }
            BuiltinBinary::Shift => {
                if both(is_integer) && !is_assignment {
                    self.unify(output, &left, span)?;
                }
            }
            BuiltinBinary::Comparison => {
                if both(is_scalar) {
                    self.unify(&left, &right, span)?;
                }
            }
        }
        Ok(())
    }

    /// `-a` and `!a` are the calls `Neg::neg(a)` and `Not::not(a)`. `*a` is a place: see
    /// [`Self::check_deref`].
    pub(super) fn check_unary(
        &mut self,
        expr: &mut Expression,
        expected: &Expectation,
    ) -> Result<Type> {
        let span = expr.span.clone();
        let ExpressionKind::Unary(e) = &mut expr.kind else {
            bail!(Self::ERROR_LEVEL, "expected a unary operator");
        };
        if matches!(e.op, UnOp::Deref(_)) {
            return self.check_deref(e, &span);
        }
        let (trait_path, method_name) = unary_op_to_trait(&e.op, Self::ERROR_LEVEL)?;
        let is_negation = matches!(e.op, UnOp::Neg(_));
        let operation_span = e.op.span().into_owned();
        // The operators the language has for numbers and `bool` return what they are given,
        // so what is expected of the result is expected of the operand.
        let operand_type = self.check_expr(&mut e.base, expected)?;
        let (call, output) = self.trait_method_call(
            trait_path,
            method_name,
            vec![(*e.base).clone()],
            1,
            &span,
            OperatorUse {
                span: operation_span,
                symbol: Some(if is_negation { "-" } else { "!" }),
                unary: true,
            },
        )?;
        expr.kind = call.into();
        let operand_type = self.table.shallow_resolve(&operand_type);
        let is_builtin = if is_negation {
            is_integer(&operand_type) || is_float(&operand_type)
        } else {
            is_integer(&operand_type) || operand_type == Type::BOOL
        };
        if is_builtin {
            let result = self.unify(&output, &operand_type, &span);
            self.report_error(result);
        }
        Ok(output)
    }

    /// `*a`. A reference, a raw pointer and a `Box` are dereferenced by the language;
    /// anything else through its `Deref` impl, which says what the type of the place is.
    /// The call of `deref` or `deref_mut` is put in by [`Self::bind_place_operators`].
    fn check_deref(&mut self, e: &mut UnaryExpression, span: &Span) -> Result<Type> {
        let base_type = self.check_expr(&mut e.base, &Expectation::None)?;
        let base_type = self.structurally_resolve(&base_type, &e.base.span, "a dereference")?;
        let builtin_target = match &base_type {
            Type::Ref(reference) => Some(reference.target().clone()),
            Type::Pointer(pointer) => Some(pointer.target().clone()),
            _ => base_type.box_target().cloned(),
        };
        if let Some(target) = builtin_target {
            return Ok(target);
        }
        match self.overloaded_deref_target(&base_type, span)? {
            Some(target) => Ok(target),
            None => bail!(Error::new(
                ErrorId::DerefMutFailed,
                span,
                format!(
                    "{} cannot be dereferenced",
                    display(&self.table.resolve(&base_type).description_for_error())
                ),
                "not a reference",
                Self::ERROR_LEVEL,
            )),
        }
    }

    /// The types to look through, starting at `base_type`, to arrive at one that
    /// implements `Index<index_type>`, and that type.
    fn index_steps(
        &mut self,
        base_type: &Type,
        index_type: &Type,
        span: &Span,
    ) -> Result<(Vec<AutoderefStep>, Type)> {
        let needed_by = "indexing";
        let base_type = self.structurally_resolve(base_type, span, needed_by)?;
        let mut current = self.table.resolve(&base_type);
        let mut steps = Vec::new();
        let mut visited = Vec::new();
        loop {
            let index =
                self.well_known_trait(&WELL_KNOWN.traits.index, vec![index_type.clone()])?;
            if self.may_hold(&current, &index, span)? {
                return Ok((steps, current));
            }
            visited.push(current.clone());
            if steps.len() >= MAX_AUTODEREF_STEPS {
                break;
            }
            match self.autoderef_step(&current, span, needed_by)? {
                Some(step) => {
                    current = step.target.clone();
                    steps.push(step);
                }
                None => break,
            }
        }
        // A type that can be indexed, only not by this, is a different mistake.
        let mut by_another_type = false;
        for type_ in &visited {
            let any = self.fresh_type(span);
            let index = self.well_known_trait(&WELL_KNOWN.traits.index, vec![any])?;
            by_another_type |= self.may_hold(type_, &index, span)?;
        }
        let base = display(&self.table.resolve(&base_type).description_for_error());
        if by_another_type {
            let index = display_type(&self.table.resolve(index_type));
            bail!(Error::new(
                ErrorId::MissingOperatorTraitImplementation,
                span,
                format!("{base} cannot be indexed by `{index}`"),
                format!("`Index<{index}>` is not implemented"),
                Self::ERROR_LEVEL,
            ));
        }
        bail!(Error::new(
            ErrorId::MissingOperatorTraitImplementation,
            span,
            format!("{base} cannot be indexed"),
            "`Index` is not implemented",
            Self::ERROR_LEVEL,
        ))
    }

    /// `a[i]`: the place `Index::Output` of the first type that `a` can be seen as and
    /// that can be indexed by the type of `i`. The call of `index` or `index_mut` is put
    /// in by [`Self::bind_place_operators`].
    pub(super) fn check_index(&mut self, expr: &mut Expression) -> Result<Type> {
        let span = expr.span.clone();
        let ExpressionKind::Index(e) = &mut expr.kind else {
            bail!(Self::ERROR_LEVEL, "expected an index expression");
        };
        let base_type = self.check_expr(&mut e.base, &Expectation::None)?;
        let index_type = self.check_expr(&mut e.index, &Expectation::None)?;
        let bracket_span = e.bracket_span.clone();
        let (_, indexed) = self.index_steps(&base_type, &index_type, &bracket_span)?;
        let index = self.well_known_trait(&WELL_KNOWN.traits.index, vec![index_type])?;
        self.register_predicate(
            &Predicate::Trait(TraitPredicate {
                self_type: indexed.clone(),
                trait_: index.clone(),
            }),
            ObligationCause::Expression { span: bracket_span },
        );
        let output =
            UnresolvedAssociatedType::new(indexed, index, Ident::new("Output", span.clone()));
        Ok(self.normalize(&output.into(), &span))
    }

    /// Put in the calls that `*a` and `a[i]` stand for, now that it is known which of
    /// these places are written through.
    pub fn bind_place_operator(&mut self, expr: &mut Expression) -> Result<()> {
        match &expr.kind {
            ExpressionKind::Unary(e) => {
                if matches!(e.op, UnOp::Deref(_)) {
                    self.bind_deref(expr)?;
                }
            }
            ExpressionKind::Index(_) => self.bind_index(expr)?,
            _ => {}
        }
        Ok(())
    }

    fn bind_deref(&mut self, expr: &mut Expression) -> Result<()> {
        let span = expr.span.clone();
        let place_type = expr.type_.clone();
        let ExpressionKind::Unary(e) = &mut expr.kind else {
            return Ok(());
        };
        let base_type = self.table.resolve(&e.base.type_);
        // What the language dereferences is done. So is a `*` that was bound already: it
        // is the dereference of the reference that `deref` returns.
        if base_type.pointee().is_some() || base_type.box_target().is_some() {
            return Ok(());
        }
        // An error in the operand, which was reported.
        if base_type.is_unknown() {
            return Ok(());
        }
        let mutable = e.is_mutable_place;
        let (trait_path, method_name) = if mutable {
            (&WELL_KNOWN.traits.deref_mut, "deref_mut")
        } else {
            (&WELL_KNOWN.traits.deref, "deref")
        };
        let trait_ = self.well_known_trait(trait_path, Vec::new())?;
        if !self.may_hold(&base_type, &trait_, &span)? {
            // That it cannot be dereferenced at all was said when the `*` was checked.
            let deref = self.well_known_trait(&WELL_KNOWN.traits.deref, Vec::new())?;
            if !mutable || !self.may_hold(&base_type, &deref, &span)? {
                return Ok(());
            }
            bail!(Error::new(
                ErrorId::DerefMutFailed,
                &span,
                format!(
                    "{} cannot be dereferenced as mutable",
                    display(&base_type.description_for_error())
                ),
                "`DerefMut` is not implemented",
                Self::ERROR_LEVEL,
            ));
        }
        let base = Expression::new_reference((*e.base).clone(), mutable);
        let (mut call, output) = self.trait_method_call(
            trait_path,
            method_name,
            vec![base],
            1,
            &span,
            implicit(&span),
        )?;
        call.is_place_operator = true;
        let reference = RefType::new(place_type, mutable).into();
        self.unify(&reference, &output, &span)?;
        *e.base = Expression {
            type_: reference,
            span,
            kind: call.into(),
        };
        Ok(())
    }

    fn bind_index(&mut self, expr: &mut Expression) -> Result<()> {
        let span = expr.span.clone();
        let place_type = expr.type_.clone();
        let ExpressionKind::Index(e) = &mut expr.kind else {
            return Ok(());
        };
        let mutable = e.is_mutable_place;
        let bracket_span = e.bracket_span.clone();
        let base_span = e.base.span.clone();
        let base_type = self.table.resolve(&e.base.type_);
        let index_type = self.table.resolve(&e.index.type_);
        // An error in an operand, which was reported.
        if base_type.is_unknown() || self.table.resolve(&place_type).is_unknown() {
            return Ok(());
        }
        let (steps, indexed) = self.index_steps(&base_type, &index_type, &bracket_span)?;
        let (trait_path, method_name) = if mutable {
            (&WELL_KNOWN.traits.index_mut, "index_mut")
        } else {
            (&WELL_KNOWN.traits.index, "index")
        };
        let trait_ = self.well_known_trait(trait_path, vec![index_type])?;
        if !self.may_hold(&indexed, &trait_, &bracket_span)? {
            bail!(Error::new(
                ErrorId::MissingOperatorTraitImplementation,
                &bracket_span,
                format!(
                    "{} cannot be indexed as mutable",
                    display(&base_type.description_for_error())
                ),
                "`IndexMut` is not implemented",
                Self::ERROR_LEVEL,
            ));
        }
        let mut base = (*e.base).clone();
        if mutable {
            base.mark_mutable_place();
        }
        for step in &steps {
            base = self.apply_autoderef_step(base, step, mutable, &base_span);
            // The dereference that was just written may be one through `Deref`.
            self.bind_place_operator(&mut base)?;
        }
        let arguments = vec![Expression::new_reference(base, mutable), (*e.index).clone()];
        let (mut call, output) = self.trait_method_call(
            trait_path,
            method_name,
            arguments,
            2,
            &span,
            implicit(&bracket_span),
        )?;
        call.is_place_operator = true;
        let reference: Type = RefType::new(place_type, mutable).into();
        self.unify(&reference, &output, &span)?;
        // An index is not a bare call: it is a dereference of what the call returns, and
        // that dereference is the place.
        expr.kind = ExpressionKind::Unary(UnaryExpression {
            base: Box::new(Expression {
                type_: reference,
                span: span.clone(),
                kind: call.into(),
            }),
            is_mutable_place: mutable,
            op: UnOp::Deref(syn::Token![*](span.clone())),
            span,
        });
        Ok(())
    }

    /// Coerce an argument that was checked before the call containing that argument was
    /// built.
    pub(super) fn coerce_checked_argument(
        &mut self,
        argument: &mut Expression,
        input: &Type,
    ) -> Result<()> {
        let found = argument.type_.clone();
        let result = self.coerce(argument, &found, input, CoercionSite::Argument);
        self.report_error(result);
        Ok(())
    }
}
