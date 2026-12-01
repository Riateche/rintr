use {
    crate::{
        Context, Error, ErrorId, Result, ScopePath,
        definitions::{ParamMapping, ParameterValue, Parameters, SubstitutionContext},
        error::WithErrSpan,
        infer::{Predicate, VarId, VarKind, VarOrigin},
        type_::{ClosureType, Type},
        type_check::{
            BlockOrExpression, FunctionBody, LocalId,
            check::{CoercionSite, Expectation, context::Checker},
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

/// A type in the checked tree that still mentions a variable nobody told the checker
/// about. It was put there by a helper of the fixpoint loop, which expects a later round
/// of the loop to resolve it.
const UNTRACKED_VARIABLE: &str = "a node built by the fixpoint loop that needs another round";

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
                // The arguments are the first statements of the block, and its tail
                // expression is coerced to the return type like that of any block.
                self.check_block(block, &Expectation::HasType(return_type))?;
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
    ///
    /// Returns the construct the checker has to give up on, if it comes to that.
    pub(super) fn finish(
        &mut self,
        mut tree: BlockOrExpression,
    ) -> Result<std::result::Result<FunctionOrConstBody, &'static str>> {
        self.process_obligations()?;
        self.bind_place_operators(&mut tree)?;
        if let Some(construct) = self.gave_up_on() {
            return Ok(Err(construct));
        }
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
        let Some(plans) = self.plan_closures(&tree, &mapping)? else {
            return Ok(Err(UNTRACKED_VARIABLE));
        };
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
        if has_variables(&tree, &locals)? {
            return Ok(Err(UNTRACKED_VARIABLE));
        }
        self.resolve_casts(&mut tree)?;
        install_closures(self.closure_env(), &mut tree, &plans, &|local| {
            locals
                .get(local)
                .cloned()
                .context(Self::ERROR_LEVEL, "unknown local")
        })?;

        Ok(Ok(match (&self.input.syn_repr, tree) {
            (SynFnOrConst::Fn(syn_repr), BlockOrExpression::Block(block)) => {
                let return_type = self
                    .input
                    .type_
                    .as_fn()
                    .context(Self::ERROR_LEVEL, "function type must be fn")?
                    .return_type()
                    .clone();
                FunctionBody::new(
                    locals,
                    return_type,
                    block,
                    self.input.knowns.clone(),
                    syn_repr.clone(),
                )
                .into()
            }
            (SynFnOrConst::Const(syn_repr), BlockOrExpression::Expression(expression)) => {
                ConstBody::new(
                    locals,
                    expression,
                    self.input.knowns.clone(),
                    syn_repr.clone(),
                )
                .into()
            }
            _ => crate::bail!(Self::ERROR_LEVEL, "body kind mismatch"),
        }))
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
            self.report_unless_gave_up(result)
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
    ///
    /// Returns `None` if a type that this depends on mentions a variable the checker was
    /// not told about.
    fn plan_closures(
        &self,
        tree: &BlockOrExpression,
        mapping: &ParamMapping,
    ) -> Result<Option<IndexMap<ScopePath, ClosurePlan>>> {
        let plans = RefCell::new(IndexMap::new());
        let complete = self.plan_closures_in(tree.node(), mapping, &plans)?;
        Ok(complete.then(|| plans.into_inner()))
    }

    fn plan_closures_in(
        &self,
        node: Node<'_>,
        mapping: &ParamMapping,
        plans: &RefCell<IndexMap<ScopePath, ClosurePlan>>,
    ) -> Result<bool> {
        let substitution = SubstitutionContext::new(
            self.definitions,
            mapping,
            &self.input.knowns,
            Self::ERROR_LEVEL,
        );
        let mut complete = true;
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
            complete &= self.plan_closures_in(Node::Expression(&closure.body), mapping, plans)?;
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
            .or_err_span(&closure.spans.full)?;
            match plan {
                Some(plan) => {
                    plans.borrow_mut().insert(closure.scope_path.clone(), plan);
                }
                None => complete = false,
            }
            Ok(())
        })?;
        Ok(complete)
    }

    /// Report every closure that was used where one of the `Fn` traits is required and
    /// that does not implement it.
    fn verify_closure_kinds(&mut self, plans: &IndexMap<ScopePath, ClosurePlan>) -> Result<()> {
        let mut reported = Vec::new();
        for obligation in self.fulfillment.take_closure_bounds() {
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
            let kind = plans
                .get(scope_path)
                .context(Self::ERROR_LEVEL, "closure without a plan")?
                .kind();
            if kind.implements(required) {
                continue;
            }
            let key = (
                scope_path.clone(),
                required,
                obligation.cause.span().byte_range(),
            );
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
            for bound_span in obligation.cause.bound_spans() {
                error = error.with_detail(bound_span, "required by this bound");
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
        &self,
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
            }
        }
    }

    fn collect_unresolved(
        &self,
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
        let origin = self.table.origin(unresolved.var);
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
            "cannot infer type",
            Self::ERROR_LEVEL,
        );
        if let VarOrigin::GenericParam { param, .. } = origin {
            error = error.with_detail(param, "generic parameter defined here");
        }
        errors.push(error);
    }

    /// Decide what every cast in the body does, now that the types on both sides of it
    /// are known, and reject the ones that are not allowed.
    fn resolve_casts(&mut self, tree: &mut BlockOrExpression) -> Result<()> {
        let mut context = self.legacy();
        visit_mut(tree.node_mut(), &mut |node| {
            if let NodeMut::Expression(Expression {
                kind: ExpressionKind::Cast(cast),
                ..
            }) = node
            {
                // A cast that a coercion made knows what it does, but its operand is as
                // the coercion found it.
                cast.reborrow_mutable_operand(&mut context);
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
