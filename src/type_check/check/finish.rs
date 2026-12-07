use {
    crate::{
        Context, Error, ErrorId, Result, ScopePath,
        definitions::{ParamMapping, ParameterValue, Parameters, SubstitutionContext},
        error::WithErrSpan,
        infer::{ObligationCause, Oracle, Predicate, TraitPredicate, VarId, VarKind, VarOrigin},
        type_::{ClosureType, Type},
        type_check::{
            BlockOrExpression, FunctionBody, LocalId,
            check::{Because, CoercionSite, Expectation, context::Checker, display, display_type},
            closure::{
                CaptureTypes, ClosureEnv, ClosureKind, ClosurePlan, closure_struct_type,
                install_closures, plan_closure,
            },
            const_::ConstBody,
            expression::{Expression, ExpressionKind},
            resolver::{FunctionOrConstBody, SynFnOrConst},
            visit::{Node, NodeMut, visit, visit_mut},
        },
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::{cell::RefCell, collections::HashSet, mem},
};

/// What is wrong when a type in the checked tree mentions a variable that the table does
/// not know.
const UNTRACKED_VARIABLE: &str = "a type in the checked body mentions an untracked variable";

impl Checker<'_> {
    /// Check the whole body against the declared type of its function or const.
    pub(super) fn check_body(&mut self, tree: &mut BlockOrExpression) -> Result<()> {
        let span = self.input.syn_repr.primary_span().into_owned();
        match tree {
            BlockOrExpression::Block(block) => {
                let fn_type = self
                    .input
                    .type_
                    .as_fn()
                    .context(Self::ERROR_LEVEL, "function type must be fn")?;
                let return_type = self.normalize(fn_type.return_type(), &span);
                self.return_type = Some(return_type.clone());
                self.return_reason = self.input.syn_repr.as_fn().map(|syn_repr| {
                    let text = if syn_repr.has_return_type() {
                        format!(
                            "expected `{}` because of return type",
                            display_type(&return_type)
                        )
                    } else {
                        "expected `()` because of default return type".into()
                    };
                    Because {
                        span: syn_repr.return_type_span().into_owned(),
                        text,
                    }
                });
                let because = self.return_reason.clone();
                // The arguments are the first statements of the block, and its tail
                // expression is coerced to the return type like that of any block.
                self.check_block_because(
                    block,
                    &Expectation::HasType(return_type),
                    because.as_ref(),
                )?;
            }
            BlockOrExpression::Expression(expression) => {
                let declared = self.normalize(&self.input.type_.clone(), &span);
                self.check_coercible(expression, &declared, CoercionSite::Other)?;
                // The type of the body is the type of the place its value is written to,
                // and that is a place for a value of the declared type even when the body
                // never produces one.
                if self.table.shallow_resolve(&expression.type_).is_never() {
                    expression.type_ = declared;
                }
            }
        }
        Ok(())
    }

    /// Settle everything the pass over the body left open, write what was inferred into
    /// the tree and turn it into the analysed body.
    pub(super) fn finish(&mut self, mut tree: BlockOrExpression) -> Result<FunctionOrConstBody> {
        self.process_obligations()?;
        self.bind_place_operators(&mut tree)?;
        self.process_obligations()?;
        self.infer_from_casts();
        self.apply_fallbacks();
        self.process_obligations()?;
        if !self.has_errors() {
            self.report_unresolved(&tree)?;
        }
        if self.has_errors() {
            return Err(self.combined_error());
        }

        // The closures are made known before anything that mentions their types is
        // written into the tree: a call that passes a closure verifies its bounds then.
        let closure_types = self.closure_types();
        let mapping = self.write_back_mapping(&closure_types)?;
        let plans = self.plan_closures(&tree, &mapping)?;
        // Which of the `Fn` traits a closure implements could not be told before.
        self.verify_closure_kinds(&plans)?;
        if self.has_errors() {
            return Err(self.combined_error());
        }

        // From here on the tree mentions no variable of the table.
        let substitution = SubstitutionContext::new(
            self.definitions,
            &mapping,
            &self.input.knowns,
            Self::ERROR_LEVEL,
        );
        let mut tree = match &mut tree {
            BlockOrExpression::Block(block) => block.substitute_params(substitution)?.into(),
            BlockOrExpression::Expression(expression) => {
                BlockOrExpression::Expression(expression.substitute_params(substitution)?)
            }
        };
        let mut locals = IndexMap::<LocalId, Type>::new();
        for (local, type_) in &self.locals {
            let type_ = type_
                .substitute_params(substitution)
                .or_err_span(local.ident().span())?;
            locals.insert(local.clone(), type_);
        }
        // Every variable is handed out by the table, so none can be left.
        if has_variables(&tree, &locals)? {
            crate::bail!(Self::ERROR_LEVEL, "{UNTRACKED_VARIABLE}");
        }
        // The closures are still where they were written, so each one is checked in the
        // context it is written in.
        self.check_unsafety(&tree)?;
        if self.has_errors() {
            return Err(self.combined_error());
        }
        self.resolve_casts(&mut tree)?;
        // After the casts, so that a cast that is not possible is what gets reported for
        // an operand that is also not mutable, and before the closures are moved out, so
        // that what a closure captures is as mutable as it is declared.
        self.check_mutability(&tree)?;
        if self.has_errors() {
            return Err(self.combined_error());
        }
        install_closures(self.closure_env(), &mut tree, &plans, &|local| {
            locals
                .get(local)
                .cloned()
                .context(Self::ERROR_LEVEL, "unknown local")
        })?;

        Ok(match (&self.input.syn_repr, tree) {
            (SynFnOrConst::Fn(syn_repr), BlockOrExpression::Block(block)) => {
                let signature = self
                    .input
                    .type_
                    .as_fn()
                    .context(Self::ERROR_LEVEL, "function type must be fn")?
                    .clone();
                let return_type = signature.return_type().clone();
                FunctionBody::new(
                    self.input.scope_path.clone(),
                    locals,
                    return_type,
                    block,
                    self.input.knowns.clone(),
                    syn_repr.clone(),
                    Some(signature),
                )
                .into()
            }
            (SynFnOrConst::Const(syn_repr), BlockOrExpression::Expression(expression)) => {
                ConstBody::new(
                    self.input.scope_path.clone(),
                    locals,
                    expression,
                    self.input.knowns.clone(),
                    syn_repr.clone(),
                )
                .into()
            }
            _ => crate::bail!(Self::ERROR_LEVEL, "body kind mismatch"),
        })
    }

    /// Put in the calls that the overloaded `*a` and `a[i]` in the body stand for. Only now
    /// is it known which of these places are written through.
    fn bind_place_operators(&mut self, tree: &mut BlockOrExpression) -> Result<()> {
        let root = match tree {
            BlockOrExpression::Block(block) => NodeMut::Block(block),
            BlockOrExpression::Expression(expression) => NodeMut::Expression(expression),
        };
        visit_mut(root, &mut |node| {
            let NodeMut::Expression(expression) = node else {
                return Ok(());
            };
            let result = self.bind_place_operator(expression);
            self.report_error(result);
            Ok(())
        })
    }

    fn closure_env(&self) -> ClosureEnv<'_> {
        ClosureEnv {
            definitions: self.definitions,
            all_params: self.all_params,
            knowns: &self.input.knowns,
        }
    }

    /// The struct that the type of each closure of the body turns into.
    fn closure_types(&self) -> ParamMapping {
        let env = self.closure_env();
        ParamMapping::from_type_pairs(self.closures.keys().map(|scope_path| {
            (
                ClosureType::new(scope_path.clone()).into(),
                closure_struct_type(env, scope_path).into(),
            )
        }))
    }

    /// What rewrites a type of the checker into the type that is written into the tree:
    /// every variable is replaced by what it was resolved to, and the type of a closure by
    /// the struct the closure turns into.
    fn write_back_mapping(&self, closure_types: &ParamMapping) -> Result<ParamMapping> {
        let substitution = SubstitutionContext::new(
            self.definitions,
            closure_types,
            &self.input.knowns,
            Self::ERROR_LEVEL,
        );
        let mut mapping = self
            .table
            .resolution_mapping()
            .substitute_params(substitution)?;
        mapping.add_from(closure_types.clone());
        Ok(mapping)
    }

    /// Work out what every closure in the body captures and which of the `Fn` traits it
    /// implements. `mapping` is what tells the final types of the tree.
    fn plan_closures(
        &self,
        tree: &BlockOrExpression,
        mapping: &ParamMapping,
    ) -> Result<IndexMap<ScopePath, ClosurePlan>> {
        let plans = RefCell::new(IndexMap::new());
        self.plan_closures_in(tree.node(), mapping, &plans)?;
        Ok(plans.into_inner())
    }

    fn plan_closures_in(
        &self,
        node: Node<'_>,
        mapping: &ParamMapping,
        plans: &RefCell<IndexMap<ScopePath, ClosurePlan>>,
    ) -> Result<()> {
        let substitution = SubstitutionContext::new(
            self.definitions,
            mapping,
            &self.input.knowns,
            Self::ERROR_LEVEL,
        );
        visit(node, &mut |node| {
            let Node::Expression(expression) = node else {
                return Ok(());
            };
            let ExpressionKind::Closure(closure) = &expression.kind else {
                return Ok(());
            };
            if plans.borrow().contains_key(&closure.scope_path) {
                return Ok(());
            }
            // The closures in a closure come first: what they capture, it captures. Among
            // the others the order is the one they are written in, so that a closure that
            // captures another finds it known.
            self.plan_closures_in(Node::Expression(&closure.body), mapping, plans)?;
            let signature = self
                .closures
                .get(&closure.scope_path)
                .context(Self::ERROR_LEVEL, "closure that was not checked")?;
            let argument_types = signature
                .arguments
                .iter()
                .map(|type_| type_.substitute_params(substitution))
                .collect::<Result<Vec<_>>>()
                .or_err_span(&closure.spans.full)?;
            let return_type = signature
                .return_type
                .substitute_params(substitution)
                .or_err_span(&closure.spans.full)?;
            let types = CaptureTypes {
                resolve: &|type_| type_.substitute_params(substitution),
                local_type: &|local| {
                    self.locals
                        .get(local)
                        .context(Self::ERROR_LEVEL, "unknown local")?
                        .substitute_params(substitution)
                },
                nested: &|scope_path| plans.borrow().get(scope_path).map(ClosurePlan::captures),
            };
            let plan = plan_closure(
                self.closure_env(),
                &types,
                closure,
                &argument_types,
                &return_type,
            )
            .or_err_span(&closure.spans.full)?
            .context(Self::ERROR_LEVEL, UNTRACKED_VARIABLE)
            .or_err_span(&closure.spans.full)?;
            plans.borrow_mut().insert(closure.scope_path.clone(), plan);
            Ok(())
        })
    }

    /// Report every closure that was used where one of the `Fn` traits is required and
    /// that does not implement it.
    fn verify_closure_kinds(&mut self, plans: &IndexMap<ScopePath, ClosurePlan>) -> Result<()> {
        // A bound on one of the `Fn` traits also asks for the ones it inherits from. What
        // is reported is the bound as it is written, which is the one with the shortest
        // way to it.
        let mut bounds = self.fulfillment.take_closure_bounds();
        bounds.sort_by_key(|obligation| obligation.cause.bound_spans().len());
        let mut reported = Vec::new();
        for obligation in bounds {
            let Predicate::Trait(predicate) = &obligation.predicate else {
                continue;
            };
            let Type::Closure(closure) = &predicate.self_type else {
                continue;
            };
            let Some(required) =
                ClosureKind::from_trait_path(predicate.trait_.trait_().trait_path())
            else {
                continue;
            };
            let scope_path = closure.closure_scope_path();
            let plan = plans
                .get(scope_path)
                .context(Self::ERROR_LEVEL, "closure without a plan")?;
            let kind = plan.kind();
            if kind.implements(required) {
                continue;
            }
            let key = (scope_path.clone(), obligation.cause.span().byte_range());
            if reported.contains(&key) {
                continue;
            }
            reported.push(key);
            let closure_span = self
                .closure_descriptor(scope_path)
                .context(Self::ERROR_LEVEL, "missing registered closure")?
                .spans
                .arguments
                .clone();
            let (required, kind) = (required.trait_name(), kind.trait_name());
            let mut error = Error::new(
                ErrorId::TraitBoundNotSatisfied,
                &closure_span,
                format!(
                    "expected a closure that implements the `{required}` trait, but this \
                     closure only implements `{kind}`"
                ),
                format!("this closure implements `{kind}`, not `{required}`"),
                Self::ERROR_LEVEL,
            );
            if let Some(reason) = plan.kind_reason() {
                let does = match plan.kind() {
                    ClosureKind::FnOnce => "moves the variable",
                    ClosureKind::Fn | ClosureKind::FnMut => "mutates the variable",
                };
                error = error.with_detail(
                    &reason.span,
                    format!(
                        "closure is `{kind}` because it {does} `{}` here",
                        reason.local
                    ),
                );
            }
            for (bound_span, note) in obligation.cause.bound_notes() {
                error = error.with_detail(bound_span, note);
            }
            self.report(error);
        }
        Ok(())
    }

    /// Let the casts say what nothing else did. Converting a value to a type that is not
    /// known is not a conversion, so `x as _` is whatever `x` is if nothing around it says
    /// otherwise, and for the same reason `r as *const _` points to what `r` does.
    fn infer_from_casts(&mut self) {
        for cast in mem::take(&mut self.deferred_casts) {
            let source = self.table.shallow_resolve(&cast.source);
            let destination = self.table.shallow_resolve(&cast.destination);
            if destination.is_unknown() {
                self.try_unify(&destination, &source);
                continue;
            }
            let (Type::Ref(_) | Type::Pointer(_), Type::Pointer(_)) = (&source, &destination)
            else {
                continue;
            };
            if let (Some(source_target), Some(destination_target)) =
                (source.pointee(), destination.pointee())
            {
                if self.table.shallow_resolve(destination_target).is_unknown() {
                    self.try_unify(destination_target, source_target);
                }
            }
        }
    }

    /// Assign a concrete type to an unresolved unsuffixed literal or a diverging expression.
    fn apply_fallbacks(&mut self) {
        let fallbacks: Vec<(VarId, Type)> = self
            .table
            .unresolved_vars()
            .filter_map(|(var, kind, _)| match kind {
                VarKind::Integer => Some((var, Type::I32)),
                VarKind::Float => Some((var, Type::F64)),
                VarKind::General => self.table.is_diverging(var).then_some((var, Type::Never)),
                VarKind::Const => None,
            })
            .collect();
        for (var, fallback) in fallbacks {
            self.table.resolve_var(var, &fallback);
        }
    }

    /// Report what the tree needs to know and nothing determined.
    fn report_unresolved(&mut self, tree: &BlockOrExpression) -> Result<()> {
        // One error per variable, however many places it shows up in.
        let mut reported = HashSet::new();
        let mut errors = Vec::new();
        visit(tree.node(), &mut |node| {
            match node {
                Node::Expression(expression) => {
                    if let ExpressionKind::FunctionPointer(pointer) = &expression.kind {
                        let definition = &pointer.definition;
                        for params in [Some(definition.params()), definition.impl_or_trait_params()]
                            .into_iter()
                            .flatten()
                        {
                            self.collect_unresolved_arguments(
                                params,
                                &expression.span,
                                &mut reported,
                                &mut errors,
                            );
                        }
                    }
                    self.collect_unresolved(
                        &expression.type_,
                        &expression.span,
                        &mut reported,
                        &mut errors,
                    );
                }
                Node::Pattern(pattern) => self.collect_unresolved(
                    &pattern.type_,
                    &pattern.syn_repr.span(),
                    &mut reported,
                    &mut errors,
                ),
                Node::Block(_) | Node::Local(_) => {}
            }
            Ok(())
        })?;
        for error in errors {
            self.report(error);
        }
        Ok(())
    }

    fn collect_unresolved_arguments(
        &mut self,
        params: &Parameters,
        span: &Span,
        reported: &mut HashSet<VarId>,
        errors: &mut Vec<Error>,
    ) {
        for value in params.values() {
            match value {
                ParameterValue::Type(type_) => {
                    self.collect_unresolved(type_, span, reported, errors)
                }
                ParameterValue::Const(value) => {
                    let array = crate::type_::ArrayType::new(Type::UNIT, value.clone()).into();
                    self.collect_unresolved(&array, span, reported, errors)
                }
                ParameterValue::Region(_) => {}
            }
        }
    }

    fn collect_unresolved(
        &mut self,
        type_: &Type,
        span: &Span,
        reported: &mut HashSet<VarId>,
        errors: &mut Vec<Error>,
    ) {
        let Err(unresolved) = self.table.fully_resolve(type_) else {
            return;
        };
        if !reported.insert(unresolved.var) {
            return;
        }
        let origin = self.table.origin(unresolved.var).cloned();
        // A variable the table never heard of is not something the code being checked
        // left open. It is dealt with after the tree has been written back.
        let Some(origin) = origin.filter(|origin| !matches!(origin, VarOrigin::Unspecified)) else {
            return;
        };
        if origin.is_tainted() {
            return;
        }
        let origin_span = origin.span().unwrap_or_else(|| span.clone());
        let mut error = Error::new(
            ErrorId::CannotInferType,
            &origin_span,
            format!(
                "type annotations needed: cannot infer {}",
                origin.description()
            ),
            origin.hint().unwrap_or_else(|| "cannot infer type".into()),
            Self::ERROR_LEVEL,
        );
        if let VarOrigin::GenericParam { param, .. } = &origin {
            error = error.with_detail(param, "generic parameter defined here");
        }
        for (span, note) in self.ambiguity_notes(unresolved.var) {
            error = error.with_detail(&span, note);
        }
        errors.push(error);
    }

    /// If the variable `var` is left open because more than one `impl` can be the one
    /// that a requirement of the body asks for, the requirement and the `impl`s, as notes
    /// for the error about the variable.
    fn ambiguity_notes(&mut self, var: VarId) -> Vec<(Span, String)> {
        const MAX_SHOWN: usize = 3;
        let root = self.table.root(var);
        let pending: Vec<(TraitPredicate, ObligationCause)> = self
            .fulfillment
            .pending()
            .filter_map(
                |obligation| match self.table.resolve_predicate(&obligation.predicate) {
                    Predicate::Trait(predicate) => Some((predicate, obligation.cause.clone())),
                    Predicate::Projection(_) => None,
                },
            )
            .collect();
        for (predicate, cause) in pending {
            let mentions_var = self.table.occurs_in(root, &predicate.self_type)
                || predicate.trait_.params().iter().any(|value| match value {
                    ParameterValue::Type(type_) => self.table.occurs_in(root, type_),
                    ParameterValue::Region(_) | ParameterValue::Const(_) => false,
                });
            // Nothing at all is known about a type that is still a variable, and every
            // `impl` of the trait applies to it.
            if !mentions_var || predicate.self_type.is_inference_variable() {
                continue;
            }
            let Ok(headers) = self.oracle.impls(&predicate) else {
                continue;
            };
            let mut applicable = Vec::new();
            for header in headers {
                let snapshot = self.table.snapshot();
                let matches = self
                    .table
                    .match_impl(&header, &predicate, &cause, 0)
                    .is_ok();
                self.table.rollback_to(snapshot);
                if !matches {
                    continue;
                }
                let span = self
                    .oracle
                    .trait_impl(header.id)
                    .ok()
                    .and_then(|trait_impl| Some(trait_impl.syn_item()?.impl_token.span.clone()));
                applicable.extend(span);
            }
            if applicable.len() < 2 {
                continue;
            }
            let mut notes = vec![(
                cause.span().clone(),
                format!("more than one `impl` can satisfy `{}`", display(&predicate)),
            )];
            let hidden = applicable.len().saturating_sub(MAX_SHOWN);
            for span in applicable.into_iter().take(MAX_SHOWN) {
                notes.push((span, "this `impl` applies".to_owned()));
            }
            if hidden > 0 {
                let last = notes.len() - 1;
                notes[last].1 = format!("this `impl` applies, and {hidden} more");
            }
            return notes;
        }
        Vec::new()
    }

    /// Decide what every cast in the body does, now that the types on both sides of it
    /// are known, and reject the ones that are not allowed.
    fn resolve_casts(&mut self, tree: &mut BlockOrExpression) -> Result<()> {
        let mut context = self.analysis();
        visit_mut(tree.node_mut(), &mut |node| {
            if let NodeMut::Expression(Expression {
                kind: ExpressionKind::Cast(cast),
                ..
            }) = node
            {
                // A cast that a coercion made knows what it does, but its operand is as
                // the coercion found it.
                cast.reborrow_mutable_operand();
                if cast.action.is_none() {
                    cast.resolve_action(&mut context)?;
                }
            }
            Ok(())
        })
    }

    /// Every error that was reported, as the one error analysis fails with.
    pub(super) fn combined_error(&mut self) -> Error {
        let mut errors = self.take_errors();
        if errors.len() == 1 {
            return errors.remove(0);
        }
        let mut collector = crate::error::ResultCollector::new(
            Self::ERROR_LEVEL,
            &self.input.syn_repr.primary_span(),
        );
        for error in errors {
            collector.add(Err(error));
        }
        match Result::<()>::from(collector) {
            Err(error) => error,
            Ok(()) => {
                Error::new_spanless(ErrorId::Internal, "no error to report", Self::ERROR_LEVEL)
            }
        }
    }
}

/// Whether an inference variable is left anywhere in the types of the tree.
fn has_variables(tree: &BlockOrExpression, locals: &IndexMap<LocalId, Type>) -> Result<bool> {
    let mut found = locals.values().any(Type::has_unknowns);
    visit(tree.node(), &mut |node| {
        match node {
            Node::Expression(expression) => {
                found |= expression.type_.has_unknowns();
                if let ExpressionKind::FunctionPointer(pointer) = &expression.kind {
                    let definition = &pointer.definition;
                    found |= [Some(definition.params()), definition.impl_or_trait_params()]
                        .into_iter()
                        .flatten()
                        .flat_map(|params| params.values())
                        .any(ParameterValue::has_unknowns);
                }
            }
            Node::Pattern(pattern) => found |= pattern.type_.has_unknowns(),
            Node::Block(_) | Node::Local(_) => {}
        }
        Ok(())
    })?;
    Ok(found)
}
