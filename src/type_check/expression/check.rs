//! The rules of the [single-pass checker](crate::type_check::check) for expressions,
//! blocks and `let` statements.

use {
    super::{
        ExpressionKind,
        array::ArrayExpression,
        block::BlockExpression,
        break_::BreakExpression,
        call::CallExpression,
        cast::CastExpression,
        check_closure::is_closure_expression,
        condition::{Condition, Subcondition},
        deref::MAX_AUTODEREF_STEPS,
        field_access::{FieldAccessExpression, FieldLookup, field_of},
        for_loop::{ForLoopExpression, item_type},
        if_::IfExpression,
        loop_::LoopExpression,
        macro_::{MacroExpression, MacroKind},
        match_::MatchExpression,
        range::{RangeExpression, field_member},
        reference::ReferenceExpression,
        repeat::RepeatExpression,
        return_::ReturnExpression,
        struct_or_variant::{StructOrVariantExpression, field_definition},
        tuple::TupleExpression,
        while_loop::WhileLoopExpression,
    },
    crate::{
        Context, Error, ErrorId, Result, bail,
        definitions::{Bounds, ConstParameterValue, FunctionDefinition, TraitInstance},
        error::{WithErrSpan, unsupported},
        infer::{ObligationCause, Predicate, TraitPredicate, VarOrigin, bound_predicates},
        type_::{ArrayType, NumericType, PointerType, RefType, TupleType, Type},
        type_check::{
            block::Block,
            check::{
                Because, BreakScope, Checker, CoercionSite, DeferredCast, Expectation, display,
                display_type,
            },
            expression::Expression,
            label::Label,
            literal::Literal,
            local::{Local, LocalInitValue},
            member_text,
            pattern::BindingMode,
            statement::Statement,
        },
        well_known::WELL_KNOWN,
    },
    proc_macro2::Span,
    std::mem,
};

impl Checker<'_> {
    /// Check `expr` and return its type, which is also recorded on it.
    ///
    /// `expected` is only a hint: see [`Expectation`]. An error in the expression is
    /// reported and the expression gets a type that nothing is known about, so that the
    /// code around it can still be checked.
    pub fn check_expr(&mut self, expr: &mut Expression, expected: &Expectation) -> Result<Type> {
        let outer_diverges = mem::replace(&mut self.diverges, false);
        let type_ = match self.check_expr_kind(expr, expected) {
            Ok(type_) => type_,
            Err(error) => {
                self.report(error);
                self.table.fresh_type(VarOrigin::Tainted)
            }
        };
        if self.table.shallow_resolve(&type_).is_never() {
            self.diverges = true;
        }
        self.diverges |= outer_diverges;
        // The tree was built with a variable for the type of every expression, and a
        // desugaring may have used that variable in the types it wrote down: `e?` mentions
        // `<_ as Try>::Output`, where `_` is the type of `e`.
        if expr.type_.is_unknown() {
            self.try_unify(&expr.type_, &type_);
        }
        expr.type_ = type_.clone();
        Ok(type_)
    }

    /// Check `expr` where a value of type `target` is needed and a coercion is allowed.
    pub fn check_coercible(
        &mut self,
        expr: &mut Expression,
        target: &Type,
        site: CoercionSite,
    ) -> Result<()> {
        self.check_coercible_because(expr, target, site, None)
    }

    /// [`Self::check_coercible`], with what makes `target` the type that is needed.
    pub fn check_coercible_because(
        &mut self,
        expr: &mut Expression,
        target: &Type,
        site: CoercionSite,
        because: Option<&Because>,
    ) -> Result<()> {
        let found = self.check_expr(expr, &Expectation::has_type(target))?;
        let result = self.coerce(expr, &found, target, site);
        self.report_coercion(result, because);
        Ok(())
    }

    /// Report the error in the result of a coercion, with what made the type it was
    /// coerced to the expected one.
    fn report_coercion(&mut self, result: Result<()>, because: Option<&Because>) {
        let Err(error) = result else {
            return;
        };
        let error = match because {
            Some(because) => {
                if error.id() == ErrorId::TypeMismatch {
                    error.with_detail(&because.span, &because.text)
                } else {
                    error
                }
            }
            None => error,
        };
        self.report(error);
    }

    /// What says which type a `return` at this point has to produce. A closure does not
    /// say it in a place of its own.
    fn return_reason(&self) -> Option<Because> {
        if self.closure_depth > 0 {
            return None;
        }
        self.return_reason.clone()
    }

    /// Check `expr` where a value of exactly the type `type_` is needed.
    pub fn check_has_type(&mut self, expr: &mut Expression, type_: &Type) -> Result<()> {
        let found = self.check_expr(expr, &Expectation::has_type(type_))?;
        // A diverging expression cannot cause a type mismatch here.
        if self.table.shallow_resolve(&found).is_never() {
            return Ok(());
        }
        let result = self.unify(type_, &found, &expr.span);
        self.report_error(result);
        Ok(())
    }

    /// Report the error in `result`, if there is one, and go on checking.
    pub fn report_error(&mut self, result: Result<()>) {
        if let Err(error) = result {
            self.report(error);
        }
    }

    fn check_expr_kind(&mut self, expr: &mut Expression, expected: &Expectation) -> Result<Type> {
        let span = expr.span.clone();
        // These replace the expression by the call it stands for.
        match &expr.kind {
            ExpressionKind::MethodCall(_) => return self.check_method_call(expr, expected),
            ExpressionKind::Binary(_) => return self.check_binary(expr),
            ExpressionKind::Unary(_) => return self.check_unary(expr, expected),
            ExpressionKind::Index(_) => return self.check_index(expr),
            _ => {}
        }
        match &mut expr.kind {
            ExpressionKind::Array(e) => self.check_array(e, expected, &span),
            ExpressionKind::Assign(e) => {
                let place_type = self.check_expr(&mut e.left, &Expectation::None)?;
                self.check_coercible(&mut e.right, &place_type, CoercionSite::Other)?;
                Ok(Type::UNIT)
            }
            ExpressionKind::Block(e) => self.check_block_expression(e, expected, &span),
            ExpressionKind::Break(e) => self.check_break(e, &span),
            ExpressionKind::Call(e) => self.check_call(e, expected, &span),
            ExpressionKind::Cast(e) => self.check_cast(e),
            ExpressionKind::Continue(e) => {
                let label = e.label.clone().map(Label::from);
                if !self.has_jump_target(label.as_ref(), true) {
                    self.reject_jump_out_of_closure(
                        "continue",
                        ErrorId::ContinueOutsideLoop,
                        &span,
                    );
                }
                Ok(Type::Never)
            }
            ExpressionKind::FieldAccess(e) => self.check_field_access(e, &span),
            ExpressionKind::Group(e) => self.check_expr(&mut e.inner, expected),
            ExpressionKind::Parenthesized(e) => self.check_expr(&mut e.inner, expected),
            ExpressionKind::Loop(e) => self.check_loop(e, expected, &span),
            ExpressionKind::If(e) => self.check_if(e, expected, &span),
            ExpressionKind::Literal(e) => Ok(self.check_literal(&e.literal, expected, &span)),
            ExpressionKind::Macro(e) => self.check_macro(e),
            ExpressionKind::Match(e) => self.check_match(e, expected, &span),
            ExpressionKind::FunctionPointer(e) => {
                Ok(self.instantiate_function(&e.definition, &span))
            }
            ExpressionKind::LocalBindingValue(e) => self
                .locals
                .get(&e.local_id)
                .cloned()
                .context(Self::ERROR_LEVEL, "unknown local"),
            ExpressionKind::UnitStructOrVariantValue(e) => {
                let type_ = e.definition.as_type();
                Ok(self.import(&type_, &VarOrigin::Expression { span: span.clone() }, &span))
            }
            ExpressionKind::Const(e) => {
                if let Some(params) = e.definition.impl_or_trait_params() {
                    let item = format!("constant `{}`", e.definition.ident());
                    self.adopt_generic_arguments(params, &item, &span);
                    self.register_bounds(params.bounds(), &item, &span);
                }
                let type_ = e.definition.type_().clone();
                Ok(self.import(&type_, &VarOrigin::Expression { span: span.clone() }, &span))
            }
            ExpressionKind::ConstParameter(e) => Ok(self.import(
                &e.type_,
                &VarOrigin::Expression { span: span.clone() },
                &span,
            )),
            ExpressionKind::Static(e) => {
                let type_ = e.definition.type_().clone();
                Ok(self.import(&type_, &VarOrigin::Expression { span: span.clone() }, &span))
            }
            ExpressionKind::Range(e) => self.check_range(e, &span),
            ExpressionKind::Repeat(e) => self.check_repeat(e, expected, &span),
            ExpressionKind::Reference(e) => self.check_reference(e, expected),
            ExpressionKind::Return(e) => self.check_return(e, &span),
            ExpressionKind::StructOrVariant(e) => self.check_struct(e, expected, &span),
            ExpressionKind::Tuple(e) => self.check_tuple(e, expected),
            ExpressionKind::WhileLoop(e) => self.check_while(e),
            ExpressionKind::Binary(_)
            | ExpressionKind::Unary(_)
            | ExpressionKind::Index(_)
            | ExpressionKind::MethodCall(_) => {
                bail!(Self::ERROR_LEVEL, "expression is checked before this point")
            }
            ExpressionKind::ForLoop(e) => self.check_for(e),
            ExpressionKind::Closure(e) => self.check_closure(e, expected),
            ExpressionKind::Unsize(_) => {
                bail!(Self::ERROR_LEVEL, "expression is only built by the checker")
            }
        }
    }

    /// An unsuffixed literal takes the type that is expected of it when that is a type a
    /// literal of its kind can have. What it falls back to otherwise is decided when the
    /// whole body has been checked.
    pub fn check_literal(
        &mut self,
        literal: &Literal,
        expected: &Expectation,
        span: &Span,
    ) -> Type {
        let type_ = literal.type_.clone();
        self.table
            .adopt(&type_, &VarOrigin::Literal { span: span.clone() });
        let Type::Numeric(numeric) = &type_ else {
            return type_;
        };
        let Some(hint) = expected.to_option(&self.table) else {
            return type_;
        };
        let is_cast = matches!(expected, Expectation::Castable(_));
        let wanted = if numeric.is_unknown_integer() {
            match &hint {
                Type::Numeric(hint_numeric) => {
                    if hint_numeric.is_known_integer() || hint_numeric.is_unknown_integer() {
                        Some(hint.clone())
                    } else if is_cast && matches!(hint_numeric, NumericType::Char) {
                        // Only a `u8` can be cast to a `char`.
                        Some(Type::U8)
                    } else {
                        None
                    }
                }
                Type::Pointer(_) | Type::Fn(_) => is_cast.then_some(Type::USIZE),
                _ => None,
            }
        } else if numeric.is_unknown_float() {
            match &hint {
                Type::Numeric(hint_numeric) => (hint_numeric.is_known_float()
                    || hint_numeric.is_unknown_float())
                .then(|| hint.clone()),
                _ => None,
            }
        } else {
            None
        };
        if let Some(wanted) = wanted {
            self.try_unify(&wanted, &type_);
        }
        type_
    }

    /// The type of a use of the function `definition`, whose generic parameters were
    /// replaced by variables when the tree was built. What the function requires of them
    /// becomes obligations.
    fn instantiate_function(&mut self, definition: &FunctionDefinition, span: &Span) -> Type {
        let item = format!("function `{}`", definition.ident());
        if let Some(params) = definition.impl_or_trait_params() {
            self.adopt_generic_arguments(params, &item, span);
            self.register_bounds(params.bounds(), &item, span);
        }
        self.adopt_generic_arguments(definition.params(), &item, span);
        self.register_bounds(definition.params().bounds(), &item, span);
        // An item of a trait is only there for the types that implement the trait.
        if definition.implementation().is_trait_default()
            && let (Some(self_type), Some(trait_)) =
                (definition.self_type(), definition.trait_instance())
        {
            let cause = match self.operator.take() {
                Some(operator) => ObligationCause::Operator {
                    span: operator.span,
                    symbol: operator.symbol,
                    unary: operator.unary,
                    needs: Box::new(TraitPredicate {
                        self_type: self_type.clone(),
                        trait_: trait_.clone(),
                    }),
                },
                None => ObligationCause::Expression { span: span.clone() },
            };
            self.register_predicate(
                &Predicate::Trait(TraitPredicate {
                    self_type: self_type.clone(),
                    trait_: trait_.clone(),
                }),
                cause,
            );
        }
        let type_ = Type::Fn(definition.fn_type().clone());
        self.import(&type_, &VarOrigin::Expression { span: span.clone() }, span)
    }

    /// Require the bounds that `item` declares, for the use of it at `use_span`.
    fn register_bounds(&mut self, bounds: &Bounds, item: &str, use_span: &Span) {
        for bound in bound_predicates(bounds) {
            self.register_predicate(
                &bound.predicate,
                ObligationCause::ItemBound {
                    item: item.to_owned(),
                    bound_span: bound.span,
                    use_span: use_span.clone(),
                },
            );
        }
    }

    fn check_call(
        &mut self,
        e: &mut CallExpression,
        expected: &Expectation,
        span: &Span,
    ) -> Result<Type> {
        let callee = self.check_expr(&mut e.callable, &Expectation::None)?;
        let callee = self.structurally_resolve(&callee, &e.callable.span, "a call")?;
        match &callee {
            Type::Parameter(_) => {
                // A value of a generic type is called through the `Fn` trait that its
                // bounds name: `f(a)` is `Fn::call(&f, a)`.
                e.callable.type_ = callee.clone();
                e.promote_generic_fn_call(&mut self.analysis())?;
                if !matches!(e.callable.kind, ExpressionKind::FunctionPointer(_)) {
                    return self.not_a_function(&callee, &e.callable.span);
                }
                self.check_call_with(e, 1, expected, span)
            }
            Type::Closure(closure) => {
                // The call is bound to the `Fn` trait the closure turns out to implement
                // once the whole body has been checked.
                let callee = self.closure_callee(closure)?;
                self.check_call_arguments(e, &callee, 0, expected, span)
            }
            Type::Struct(_) | Type::Ref(_) | Type::Dyn(_) | Type::AssociatedType(_) => {
                bail!(unsupported(
                    &e.callable.span,
                    format!(
                        "call of a value of type `{}` through the `Fn` traits",
                        display_type(&self.table.resolve(&callee))
                    ),
                    Self::ERROR_LEVEL,
                ))
            }
            _ => self.check_call_arguments(e, &callee, 0, expected, span),
        }
    }

    fn not_a_function<T>(&mut self, callee: &Type, span: &Span) -> Result<T> {
        bail!(Error::new(
            ErrorId::ExpectedFunction,
            span,
            format!(
                "expected function, found {}",
                display_type(&self.table.resolve(callee))
            ),
            "not a function",
            Self::ERROR_LEVEL,
        ))
    }

    /// Check a call that was built for a method call or an
    /// operator. Its first `prechecked` arguments were checked before it was built.
    pub(super) fn check_call_with(
        &mut self,
        e: &mut CallExpression,
        prechecked: usize,
        expected: &Expectation,
        span: &Span,
    ) -> Result<Type> {
        let callee = self.check_expr(&mut e.callable, &Expectation::None)?;
        self.check_call_arguments(e, &callee, prechecked, expected, span)
    }

    /// Check the arguments of a call of something of type `callee` and return the type of
    /// the call. The first `prechecked` arguments were checked already.
    pub(super) fn check_call_arguments(
        &mut self,
        e: &mut CallExpression,
        callee: &Type,
        prechecked: usize,
        expected: &Expectation,
        span: &Span,
    ) -> Result<Type> {
        let callee = self.structurally_resolve(callee, &e.callable.span, "a call")?;
        let Type::Fn(fn_type) = &callee else {
            return self.not_a_function(&callee, &e.callable.span);
        };
        let inputs = fn_type.arguments();
        let output = fn_type.return_type();
        if inputs.len() != e.arguments.len() {
            let implicit = if e.has_implicit_receiver { 1 } else { 0 };
            bail!(Error::new(
                ErrorId::InvalidNumberOfArguments,
                span,
                format!(
                    "invalid number of arguments: expected {}, provided {}",
                    inputs.len().saturating_sub(implicit),
                    e.arguments.len().saturating_sub(implicit)
                ),
                "invalid number of arguments",
                Self::ERROR_LEVEL,
            ));
        }

        // What is expected of the call says what its arguments should look like before
        // they are checked: in `let x: Option<u8> = Some(1)` the literal is a `u8`. That is
        // only a hint. An argument is still coerced to the declared type of its parameter,
        // so nothing found out here may stay in the table.
        let hints = expected.only_has_type(&self.table).and_then(|expected| {
            let snapshot = self.table.snapshot();
            let hints = self.table.unify(&expected, output).is_ok().then(|| {
                inputs
                    .iter()
                    .map(|input| self.table.resolve(input))
                    .collect::<Vec<_>>()
            });
            self.table.rollback_to(snapshot);
            hints
        });
        // The closures among the arguments are checked after the other arguments: what
        // those say about the generic parameters of the function is what tells the types
        // of the parameters of a closure.
        for closures in [false, true] {
            for (index, (argument, input)) in e.arguments.iter_mut().zip(inputs).enumerate() {
                if is_closure_expression(argument) != closures {
                    continue;
                }
                if index < prechecked {
                    self.coerce_checked_argument(argument, input)?;
                    continue;
                }
                let hint = hints.as_ref().map(|hints| &hints[index]);
                self.check_call_argument(argument, input, hint)?;
            }
        }
        Ok(output.clone())
    }

    /// Check one argument of a call against `input`, the declared type of its parameter.
    /// `hint` is what the type expected of the call says the parameter is.
    fn check_call_argument(
        &mut self,
        argument: &mut Expression,
        input: &Type,
        hint: Option<&Type>,
    ) -> Result<()> {
        // What the arguments before this one said about the type of the parameter may
        // only follow from a bound: in `a.eq(b)` it is the `impl` of `PartialEq` for the
        // type of `a` that says what `b` is.
        if self.table.resolve(input).has_unknowns() {
            self.process_obligations()?;
        }
        let Some(hint) = hint else {
            let found = self.check_expr(argument, &Expectation::has_type(input))?;
            let result = self.coerce(argument, &found, input, CoercionSite::Argument);
            self.report_error(result);
            return Ok(());
        };
        // The argument is coerced to what is expected of it rather than to the declared
        // type of the parameter, which may be less specific: `Some(b)` with a `b` that is
        // a `&mut [u8]` is an `Option<&[u8]>` where one is expected. If that coercion
        // does not apply, the hint was wrong and is dropped.
        let found = self.check_expr(argument, &Expectation::has_type(hint))?;
        let snapshot = self.table.snapshot();
        let mut coerced = argument.clone();
        let hinted = self
            .coerce(&mut coerced, &found, hint, CoercionSite::Argument)
            .and_then(|()| self.unify(input, hint, &argument.span));
        match hinted {
            Ok(()) => {
                self.table.commit(snapshot);
                *argument = coerced;
            }
            Err(_) => {
                self.table.rollback_to(snapshot);
                let result = self.coerce(argument, &found, input, CoercionSite::Argument);
                self.report_error(result);
            }
        }
        Ok(())
    }

    /// A `for` loop calls `IntoIterator::into_iter` on what it iterates over and then
    /// `Iterator::next` on what that returns, matching each item with the pattern.
    fn check_for(&mut self, e: &mut ForLoopExpression) -> Result<Type> {
        let iterable_span = e.iterable.span.clone();
        let iterable_type = self.check_expr(&mut e.iterable, &Expectation::None)?;
        let into_iter = self.check_expr(&mut e.into_iter, &Expectation::None)?;
        let next = self.check_expr(&mut e.next, &Expectation::None)?;
        let (Type::Fn(into_iter), Type::Fn(next)) = (
            self.table.shallow_resolve(&into_iter),
            self.table.shallow_resolve(&next),
        ) else {
            bail!(Self::ERROR_LEVEL, "`for` loop callable is not a function");
        };
        let [iterable_argument] = into_iter.arguments() else {
            bail!(
                Self::ERROR_LEVEL,
                "`IntoIterator::into_iter` takes one argument"
            );
        };
        let [receiver] = next.arguments() else {
            bail!(Self::ERROR_LEVEL, "`Iterator::next` takes one argument");
        };
        let result = self.unify(iterable_argument, &iterable_type, &iterable_span);
        self.report_error(result);
        let iterator = RefType::new(into_iter.return_type().clone(), true).into();
        let result = self.unify(receiver, &iterator, &iterable_span);
        self.report_error(result);
        let next_return_type = self.table.shallow_resolve(next.return_type());
        let item = item_type(&next_return_type, Self::ERROR_LEVEL)?.clone();

        self.break_targets.push(BreakScope {
            label: e.label.clone().map(Into::into),
            coercion: None,
            is_labeled_block: false,
            may_break: false,
        });
        let scope = e.scope.clone();
        let result = self.in_scope(&scope, |this| -> Result<()> {
            let result = e.pattern.check(this, &item, BindingMode::Move);
            this.report_error(result);
            this.check_block(&mut e.body, &Expectation::HasType(Type::UNIT))?;
            Ok(())
        });
        self.break_targets.pop();
        result?;
        // The body may not run at all.
        self.diverges = false;
        Ok(Type::UNIT)
    }

    /// Check a block and return its type. The value of the block is its tail expression,
    /// which is coerced to the expected type when there is one.
    pub fn check_block(&mut self, block: &mut Block, expected: &Expectation) -> Result<Type> {
        self.check_block_because(block, expected, None)
    }

    /// [`Self::check_block`], with what makes the expected type the type of the block.
    pub fn check_block_because(
        &mut self,
        block: &mut Block,
        expected: &Expectation,
        because: Option<&Because>,
    ) -> Result<Type> {
        let mut coercion = self.coerce_many(expected, &block.close_brace);
        let target = coercion.target().clone();
        match self.check_statements(block, &target)? {
            Some((tail, found)) => {
                let result = self.coerce_many_push(&mut coercion, tail, &found);
                self.report_coercion(result, because);
            }
            None => {
                // A block that is left before its end produces nothing.
                if !self.diverges {
                    let result = self.coerce_many_push_unit(&mut coercion, &block.close_brace);
                    self.report_error(result);
                }
            }
        }
        Ok(self.coerce_many_finish(coercion))
    }

    /// Check the statements of `block`, and return its tail expression with its type when
    /// it has one. `target` is the type the value of the block is expected to have.
    fn check_statements<'b>(
        &mut self,
        block: &'b mut Block,
        target: &Type,
    ) -> Result<Option<(&'b mut Expression, Type)>> {
        let count = block.statements.len();
        let mut tail = None;
        for (index, statement) in block.statements.iter_mut().enumerate() {
            match statement {
                Statement::Local(local) => self.check_local(local)?,
                Statement::Expr(expr, semi) => {
                    if semi.is_some() {
                        self.check_expr(expr, &Expectation::None)?;
                    } else if index + 1 == count {
                        let found = self.check_expr(expr, &Expectation::has_type(target))?;
                        tail = Some((&mut **expr, found));
                    } else {
                        // `if c { .. }` or `match` used as a statement.
                        let found = self.check_expr(expr, &Expectation::has_type(&Type::UNIT))?;
                        if !self.table.shallow_resolve(&found).is_never() {
                            let result = self.unify(&Type::UNIT, &found, &expr.span);
                            self.report_error(result);
                        }
                    }
                }
            }
        }
        Ok(tail)
    }

    fn check_local(&mut self, local: &mut Local) -> Result<()> {
        let span = local.span.clone();
        let ascription = local
            .type_ascription
            .as_ref()
            .map(|type_| self.import(type_, &VarOrigin::Placeholder { span: span.clone() }, &span));
        let pattern_span = local.pattern.syn_repr.span().into_owned();
        let matched = match (&mut local.init_value, ascription) {
            (Some(LocalInitValue::Expression(init)), Some(ascription)) => {
                let because = local.type_ascription_span.as_ref().map(|span| Because {
                    span: span.clone(),
                    text: "expected due to this".into(),
                });
                self.check_coercible_because(
                    init,
                    &ascription,
                    CoercionSite::Other,
                    because.as_ref(),
                )?;
                ascription
            }
            (Some(LocalInitValue::Expression(init)), None) => {
                self.check_expr(init, &Expectation::None)?
            }
            (Some(LocalInitValue::Argument(_)) | None, Some(ascription)) => ascription,
            (Some(LocalInitValue::Argument(_)) | None, None) => self.fresh_type(&pattern_span),
        };
        let is_argument = matches!(local.init_value, Some(LocalInitValue::Argument(_)));
        self.irrefutable_let = local.diverge.is_none() && !is_argument;
        let result = local.pattern.check(self, &matched, BindingMode::Move);
        self.irrefutable_let = false;
        self.report_error(result);
        if let Some(diverge) = &mut local.diverge {
            // The `else` block runs instead of what follows the `let`, not before it.
            let outer_diverges = mem::replace(&mut self.diverges, false);
            self.check_expr(diverge, &Expectation::None)?;
            if !self.diverges {
                self.report(Error::new(
                    ErrorId::NonDivergingElse,
                    &diverge.span,
                    "`else` clause of `let...else` does not diverge",
                    "expected `!`: this block has to `return`, `break`, `continue` or panic",
                    Self::ERROR_LEVEL,
                ));
            }
            self.diverges = outer_diverges;
        }
        Ok(())
    }

    fn check_block_expression(
        &mut self,
        e: &mut BlockExpression,
        expected: &Expectation,
        span: &Span,
    ) -> Result<Type> {
        let scope = e.scope.clone();
        let Some(label) = &e.label else {
            return self.in_scope(&scope, |this| this.check_block(&mut e.block, expected));
        };
        // A labeled block takes its value from its tail expression or from a `break` that
        // names it, so they are all coerced to one type.
        let coercion = self.coerce_many(expected, span);
        let target = coercion.target().clone();
        self.break_targets.push(BreakScope {
            label: Some(label.clone().into()),
            coercion: Some(coercion),
            is_labeled_block: true,
            may_break: false,
        });
        let tail = self.in_scope(&scope, |this| this.check_statements(&mut e.block, &target));
        let break_scope = self
            .break_targets
            .pop()
            .context(Self::ERROR_LEVEL, "missing break scope")?;
        let mut coercion = break_scope
            .coercion
            .context(Self::ERROR_LEVEL, "missing coercion of a labeled block")?;
        match tail? {
            Some((tail, found)) => {
                let result = self.coerce_many_push(&mut coercion, tail, &found);
                self.report_error(result);
            }
            None => {
                if !self.diverges {
                    let result = self.coerce_many_push_unit(&mut coercion, &e.block.close_brace);
                    self.report_error(result);
                }
            }
        }
        if break_scope.may_break {
            // What follows the block is reached through the `break`.
            self.diverges = false;
        }
        Ok(self.coerce_many_finish(coercion))
    }

    fn check_condition(&mut self, condition: &mut Condition) -> Result<()> {
        for (index, item) in condition.items.iter_mut().enumerate() {
            let diverges_before = self.diverges;
            match item {
                Subcondition::Bool(expr) => self.check_has_type(expr, &Type::BOOL)?,
                Subcondition::Let { scrutinee, pattern } => {
                    let matched = self.check_expr(scrutinee, &Expectation::None)?;
                    let result = pattern.check(self, &matched, BindingMode::Move);
                    self.report_error(result);
                }
            }
            // Only the first part of a chain is always evaluated.
            if index > 0 {
                self.diverges = diverges_before;
            }
        }
        Ok(())
    }

    fn check_if(
        &mut self,
        e: &mut IfExpression,
        expected: &Expectation,
        span: &Span,
    ) -> Result<Type> {
        let scope = e.if_then_scope.clone();
        // Without an `else` there is nothing to produce a value when the condition does not
        // hold, so the `if` is a `()`.
        let unit = Expectation::HasType(Type::UNIT);
        let expected = if e.else_.is_some() { expected } else { &unit };
        let mut coercion = self.coerce_many(expected, span);
        let target = coercion.target().clone();

        let (condition_diverges, then_type) = self.in_scope(&scope, |this| -> Result<_> {
            this.check_condition(&mut e.condition)?;
            let condition_diverges = mem::replace(&mut this.diverges, false);
            // The block coerces its own tail expression to the type of the `if`.
            let then_type = this.check_block(&mut e.then, &Expectation::has_type(&target))?;
            Ok((condition_diverges, then_type))
        })?;
        let then_diverges = mem::replace(&mut self.diverges, false);
        let result = self.coerce_many_push_coerced(&mut coercion, &then_type, &e.then.close_brace);
        self.report_error(result);

        match &mut e.else_ {
            Some(else_) => {
                let else_type = self.check_expr(else_, &Expectation::has_type(&target))?;
                let else_diverges = mem::replace(&mut self.diverges, false);
                let result = self.coerce_many_push(&mut coercion, else_, &else_type);
                self.report_error(result);
                self.diverges = condition_diverges || (then_diverges && else_diverges);
            }
            None => {
                let result = self.coerce_many_push_unit(&mut coercion, span);
                self.report_error(result);
                self.diverges = condition_diverges;
            }
        }
        Ok(self.coerce_many_finish(coercion))
    }

    fn check_match(
        &mut self,
        e: &mut MatchExpression,
        expected: &Expectation,
        span: &Span,
    ) -> Result<Type> {
        let scrutinee_type = self.check_expr(&mut e.base, &Expectation::None)?;
        let scrutinee_diverges = mem::replace(&mut self.diverges, false);
        let mut coercion = self.coerce_many(expected, span);
        let target = coercion.target().clone();
        let mut all_arms_diverge = true;
        for arm in &mut e.arms {
            let scope = arm.scope.clone();
            self.in_scope(&scope, |this| -> Result<()> {
                let result = arm.pattern.check(this, &scrutinee_type, BindingMode::Move);
                this.report_error(result);
                if let Some(guard) = &mut arm.guard {
                    this.check_has_type(guard, &Type::BOOL)?;
                }
                // The body is not reached when the guard does not hold.
                this.diverges = false;
                let body_type = this.check_expr(&mut arm.body, &Expectation::has_type(&target))?;
                let result = this.coerce_many_push(&mut coercion, &mut arm.body, &body_type);
                this.report_error(result);
                Ok(())
            })?;
            all_arms_diverge &= mem::replace(&mut self.diverges, false);
        }
        self.diverges = scrutinee_diverges || all_arms_diverge;
        Ok(self.coerce_many_finish(coercion))
    }

    fn check_loop(
        &mut self,
        e: &mut LoopExpression,
        expected: &Expectation,
        span: &Span,
    ) -> Result<Type> {
        let coercion = self.coerce_many(expected, span);
        self.break_targets.push(BreakScope {
            label: e.label.clone().map(Into::into),
            coercion: Some(coercion),
            is_labeled_block: false,
            may_break: false,
        });
        let scope = e.scope.clone();
        let body = self.in_scope(&scope, |this| {
            this.check_block(&mut e.body, &Expectation::HasType(Type::UNIT))
        });
        let break_scope = self
            .break_targets
            .pop()
            .context(Self::ERROR_LEVEL, "missing break scope")?;
        body?;
        if !break_scope.may_break {
            // Nothing leaves the loop, so nothing follows it.
            return Ok(Type::Never);
        }
        self.diverges = false;
        let coercion = break_scope
            .coercion
            .context(Self::ERROR_LEVEL, "missing coercion of a loop")?;
        Ok(self.coerce_many_finish(coercion))
    }

    fn check_while(&mut self, e: &mut WhileLoopExpression) -> Result<Type> {
        self.break_targets.push(BreakScope {
            label: e.label.clone().map(Into::into),
            coercion: None,
            is_labeled_block: false,
            may_break: false,
        });
        let scope = e.scope.clone();
        let result = self.in_scope(&scope, |this| -> Result<bool> {
            this.check_condition(&mut e.condition)?;
            let condition_diverges = mem::replace(&mut this.diverges, false);
            this.check_block(&mut e.body, &Expectation::HasType(Type::UNIT))?;
            Ok(condition_diverges)
        });
        self.break_targets.pop();
        // The body may not run at all.
        self.diverges = result?;
        Ok(Type::UNIT)
    }

    /// The position in [`Self::break_targets`] of the construct that a `break` with this
    /// label leaves. `None` when there is none, which lowering reports.
    fn break_target_index(&self, label: Option<&Label>) -> Option<usize> {
        match label {
            Some(label) => self
                .break_targets
                .iter()
                .rposition(|target| target.label.as_ref() == Some(label)),
            None => {
                let index = self.break_targets.len().checked_sub(1)?;
                (!self.break_targets[index].is_labeled_block).then_some(index)
            }
        }
    }

    fn check_break(&mut self, e: &mut BreakExpression, span: &Span) -> Result<Type> {
        let label = e.label.clone().map(Label::from);
        let Some(index) = self.break_target_index(label.as_ref()) else {
            if !self.has_jump_target(label.as_ref(), false) {
                self.reject_jump_out_of_closure("break", ErrorId::BreakOutsideLoop, span);
            }
            if let Some(value) = &mut e.value {
                self.check_expr(value, &Expectation::None)?;
            }
            return Ok(Type::Never);
        };
        self.break_targets[index].may_break = true;
        let target = self.break_targets[index]
            .coercion
            .as_ref()
            .map(|coercion| coercion.target().clone());
        let found = match (&mut e.value, &target) {
            (Some(value), Some(target)) => {
                Some(self.check_expr(value, &Expectation::has_type(target))?)
            }
            (Some(value), None) => Some(self.check_expr(value, &Expectation::None)?),
            (None, _) => None,
        };
        // Taken out for as long as the value is added to it, and put back right after.
        if let Some(mut coercion) = self.break_targets[index].coercion.take() {
            let result = match (&mut e.value, &found) {
                (Some(value), Some(found)) => self.coerce_many_push(&mut coercion, value, found),
                _ => self.coerce_many_push_unit(&mut coercion, span),
            };
            self.break_targets[index].coercion = Some(coercion);
            self.report_error(result);
        }
        Ok(Type::Never)
    }

    fn check_return(&mut self, e: &mut ReturnExpression, span: &Span) -> Result<Type> {
        match (&mut e.value, self.return_type.clone()) {
            (Some(value), Some(return_type)) => {
                let because = self.return_reason();
                self.check_coercible_because(
                    value,
                    &return_type,
                    CoercionSite::Other,
                    because.as_ref(),
                )?;
            }
            (Some(value), None) => {
                self.check_expr(value, &Expectation::None)?;
            }
            (None, Some(return_type)) => {
                let result = self.unify(&return_type, &Type::UNIT, span);
                self.report_error(result);
            }
            (None, None) => {}
        }
        Ok(Type::Never)
    }

    fn check_tuple(&mut self, e: &mut TupleExpression, expected: &Expectation) -> Result<Type> {
        let hints = match expected.only_has_type(&self.table) {
            Some(Type::Tuple(tuple)) if tuple.fields().len() == e.fields.len() => {
                Some(tuple.fields().to_vec())
            }
            _ => None,
        };
        let mut types = Vec::with_capacity(e.fields.len());
        for (index, field) in e.fields.iter_mut().enumerate() {
            match &hints {
                Some(hints) => {
                    self.check_coercible(field, &hints[index], CoercionSite::Other)?;
                    types.push(hints[index].clone());
                }
                None => types.push(self.check_expr(field, &Expectation::None)?),
            }
        }
        Ok(TupleType::new(types).into())
    }

    /// The type the items of an array expression are expected to have, when the array is
    /// expected to be an array or to be borrowed as a slice.
    fn expected_item(&self, expected: &Expectation) -> Expectation {
        match expected.to_option(&self.table) {
            Some(Type::Array(array)) => Expectation::has_type(array.item()),
            Some(Type::Slice(slice)) => Expectation::has_type(slice.item()),
            _ => Expectation::None,
        }
    }

    fn check_array(
        &mut self,
        e: &mut ArrayExpression,
        expected: &Expectation,
        span: &Span,
    ) -> Result<Type> {
        let expected_item = self.expected_item(expected);
        let mut coercion = self.coerce_many(&expected_item, span);
        let item = coercion.target().clone();
        for element in &mut e.elements {
            let found = self.check_expr(element, &Expectation::has_type(&item))?;
            let result = self.coerce_many_push(&mut coercion, element, &found);
            self.report_error(result);
        }
        let length = ConstParameterValue::from_usize(e.elements.len());
        Ok(ArrayType::new(item, length).into())
    }

    fn check_repeat(
        &mut self,
        e: &mut RepeatExpression,
        expected: &Expectation,
        span: &Span,
    ) -> Result<Type> {
        let item = match self.expected_item(expected) {
            Expectation::HasType(item) => {
                self.check_coercible(&mut e.value, &item, CoercionSite::Other)?;
                item
            }
            _ => self.check_expr(&mut e.value, &Expectation::None)?,
        };
        // The value is copied into every item but the one it is moved into.
        if e.length.as_usize().is_none_or(|length| length > 1) {
            let copy = TraitInstance::new(
                self.definitions
                    .item_graph
                    .trait_item(&WELL_KNOWN.traits.copy)
                    .or_err_span(span)?
                    .clone(),
                Vec::new(),
            );
            self.register_predicate(
                &Predicate::Trait(TraitPredicate {
                    self_type: item.clone(),
                    trait_: copy,
                }),
                ObligationCause::Expression {
                    span: e.value.span.clone(),
                },
            );
        }
        Ok(ArrayType::new(item, e.length.clone()).into())
    }

    fn check_struct(
        &mut self,
        e: &mut StructOrVariantExpression,
        expected: &Expectation,
        span: &Span,
    ) -> Result<Type> {
        let item = e.definition.description_for_error();
        self.adopt_generic_arguments(e.definition.params(), &item, &e.path_span);
        let struct_type = self.import(
            &e.definition.as_type(),
            &VarOrigin::Expression { span: span.clone() },
            span,
        );
        // The type that is expected says what the generic arguments are before the fields
        // are looked at: in `let s: S<u8> = S { x: 1 }` the literal is a `u8`.
        if let Some(hint) = expected.only_has_type(&self.table) {
            self.try_unify(&hint, &struct_type);
        }
        let fields_result = e.check_fields(&self.analysis());
        self.report_error(fields_result);
        for field in &mut e.fields {
            let Some(definition) = field_definition(e.definition.fields(), &field.member) else {
                // Already reported above.
                self.check_expr(&mut field.value, &Expectation::None)?;
                continue;
            };
            let field_type = self.import(
                definition.type_(),
                &VarOrigin::Expression { span: span.clone() },
                &field.span,
            );
            self.check_coercible(&mut field.value, &field_type, CoercionSite::Other)?;
        }
        if let Some(rest) = &mut e.rest {
            self.check_has_type(rest, &struct_type)?;
        }
        Ok(struct_type)
    }

    fn check_range(&mut self, e: &mut RangeExpression, span: &Span) -> Result<Type> {
        self.adopt_generic_arguments(e.definition.params(), "a range", span);
        let range_type = self.import(
            &Type::Struct(e.definition.as_type()),
            &VarOrigin::Expression { span: span.clone() },
            span,
        );
        for (name, limit) in [("start", &mut e.start), ("end", &mut e.end)] {
            let Some(limit) = limit else {
                continue;
            };
            let fields = e.definition.fields();
            let field = fields
                .field_index(&field_member(name))
                .and_then(|index| fields.field_at_index(index))
                .or_err_span(&limit.span)?;
            let field_type = self.import(
                field.type_(),
                &VarOrigin::Expression { span: span.clone() },
                &limit.span,
            );
            self.check_coercible(limit, &field_type, CoercionSite::Other)?;
        }
        Ok(range_type)
    }

    fn check_reference(
        &mut self,
        e: &mut ReferenceExpression,
        expected: &Expectation,
    ) -> Result<Type> {
        // A reference that is expected to be a `&T` is a reference to something that is
        // expected to be a `T`.
        let target_hint = match expected.to_option(&self.table) {
            Some(Type::Ref(reference)) => Some(reference.target().clone()),
            Some(Type::Pointer(pointer)) => Some(pointer.target().clone()),
            _ => None,
        };
        let base_expectation = target_hint.map_or(Expectation::None, Expectation::rvalue_hint);
        let base = self.check_expr(&mut e.base, &base_expectation)?;
        Ok(if e.is_raw {
            PointerType::new(base, e.is_mutable).into()
        } else {
            RefType::new(base, e.is_mutable).into()
        })
    }

    fn check_field_access(&mut self, e: &mut FieldAccessExpression, span: &Span) -> Result<Type> {
        let base_type = self.check_expr(&mut e.base, &Expectation::None)?;
        self.structurally_resolve(&base_type, &e.base_span, "a field access")?;

        // The field is looked for on the type of the base and then on what that type
        // dereferences to, as far as it takes.
        let mut steps = Vec::new();
        let mut current = self.table.resolve(&base_type);
        let mut private_field_owner = None;
        let found = loop {
            let lookup = field_of(
                self.definitions,
                &self.input.knowns,
                Self::ERROR_LEVEL,
                &self.scope_path,
                &current,
                &e.member,
            )
            .or_err_span(&e.base_span)?;
            match lookup {
                FieldLookup::Found(found) => break Some(found),
                FieldLookup::Private => {
                    private_field_owner.get_or_insert_with(|| current.clone());
                }
                FieldLookup::Missing => {}
            }
            if steps.len() >= MAX_AUTODEREF_STEPS {
                break None;
            }
            let step = match &current {
                // A raw pointer is only dereferenced where the code says so.
                Type::Pointer(_) => None,
                _ => self.autoderef_step(&current, &e.base_span, "a field access")?,
            };
            match step {
                Some(step) => {
                    current = step.target().clone();
                    steps.push(step);
                }
                None => break None,
            }
        };

        let Some((kind, field_type)) = found else {
            if let Some(owner) = private_field_owner {
                bail!(Error::new(
                    ErrorId::UnresolvedName,
                    &e.base_span,
                    format!(
                        "field `{}` of {} is private",
                        member_text(&e.member),
                        display(&owner.description_for_error()),
                    ),
                    "private field",
                    Self::ERROR_LEVEL,
                ));
            }
            let base_type = self.table.resolve(&base_type);
            match &base_type {
                Type::Struct(_) | Type::Union(_) | Type::Tuple(_) => bail!(Error::new(
                    ErrorId::UnresolvedName,
                    &e.base_span,
                    format!(
                        "no field `{}` on {}",
                        member_text(&e.member),
                        display(&base_type.description_for_error()),
                    ),
                    "unknown field",
                    Self::ERROR_LEVEL,
                )),
                _ => bail!(Error::new(
                    ErrorId::ExpectedStruct,
                    &e.base_span,
                    format!(
                        "{} doesn't have fields",
                        display(&base_type.description_for_error())
                    ),
                    "invalid field access",
                    Self::ERROR_LEVEL,
                )),
            }
        };

        let mut base = (*e.base).clone();
        for step in &steps {
            base = self.apply_autoderef_step(base, step, e.is_mutable_place, &e.base_span);
        }
        *e.base = base;
        e.kind = Some(kind);
        Ok(self.import(
            &field_type,
            &VarOrigin::Expression { span: span.clone() },
            span,
        ))
    }

    /// A cast is checked when the whole body has been: whether it is allowed, and what it
    /// does, depends on both types, and the destination can be a `_` that only the code
    /// around the cast determines. Here the expression that is cast gets its type, with the
    /// destination as a hint.
    fn check_cast(&mut self, e: &mut CastExpression) -> Result<Type> {
        let destination = self.import(
            &e.destination_type,
            &VarOrigin::Placeholder {
                span: e.destination_type_span.clone(),
            },
            &e.destination_type_span,
        );
        let source = self.check_expr(&mut e.base, &Expectation::Castable(destination.clone()))?;
        self.deferred_casts.push(DeferredCast {
            source,
            destination: destination.clone(),
        });
        Ok(destination)
    }

    fn check_macro(&mut self, e: &mut MacroExpression) -> Result<Type> {
        match e.kind {
            // `println_old!` accepts anything that can be displayed.
            MacroKind::PrintlnOld => {
                for argument in &mut e.arguments {
                    self.check_expr(argument, &Expectation::None)?;
                }
            }
            MacroKind::Assert => {
                for (index, argument) in e.arguments.iter_mut().enumerate() {
                    if index == 0 {
                        self.check_has_type(argument, &Type::BOOL)?;
                    } else {
                        self.check_expr(argument, &Expectation::None)?;
                    }
                }
            }
            MacroKind::AssertEq => {
                let mut left_type = None;
                for (index, argument) in e.arguments.iter_mut().enumerate() {
                    match (index, &left_type) {
                        (1, Some(left_type)) => self.check_has_type(argument, left_type)?,
                        _ => {
                            let found = self.check_expr(argument, &Expectation::None)?;
                            left_type.get_or_insert(found);
                        }
                    }
                }
            }
        }
        Ok(Type::UNIT)
    }
}
