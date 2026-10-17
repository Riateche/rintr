use {
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result, ScopePath, bail,
        definitions::{
            FieldDefinition, FunctionDefinition, Knowns, ParamMapping, Parameters,
            StructDefinition, SubstitutionContext,
        },
        ensure,
        error::{ResultCollector, WithErrSpan},
        packages::Definitions,
        scoped,
        type_::{ClosureType, Type},
        type_check::{
            Binding, BindingFrameKind, BindingFrames, Block, BlockOrExpression, FunctionBody,
            LocalId, SynFn, UnknownFactory,
            closure::{CaptureMode, ClosureKind, expr_captures},
            const_::{ConstBody, SynConst},
            context::{AnalysisContext, MAX_STRENGTH},
            expression::{
                Expression, ExpressionKind, FieldAccessExpression, FieldAccessKind, FieldValue,
                FunctionPointerExpression, LocalBindingValueExpression, StructOrVariantExpression,
                UnaryExpression,
            },
            local::{Local, LocalInitValue},
            pattern::{Pattern, PatternKind},
            statement::Statement,
            visit::{Node, NodeMut, visit, visit_mut},
        },
    },
    derive_more::From,
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, cmp::max, mem, sync::Arc},
    syn::{Ident, Token, spanned::Spanned},
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynFnOrConst {
    Fn(SynFn),
    Const(SynConst),
}

/// A body to analyse: a function's statements, or a const's initializer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ScopedBody {
    Fn(#[serde(with = "serde_rc")] Arc<scoped::Block>),
    Const(#[serde(with = "serde_rc")] Arc<scoped::Expr>),
}

impl SynFnOrConst {
    #[allow(dead_code)]
    pub fn ident(&self) -> Option<&Ident> {
        match self {
            SynFnOrConst::Fn(item) => item.ident(),
            SynFnOrConst::Const(item) => Some(item.ident()),
        }
    }

    pub fn primary_span(&self) -> Cow<'_, Span> {
        match self {
            SynFnOrConst::Fn(item) => item.primary_span(),
            SynFnOrConst::Const(item) => Cow::Borrowed(item.ident().span()),
        }
    }

    pub fn as_fn(&self) -> Option<&SynFn> {
        if let Self::Fn(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynFnOrConst::Fn(item) => item.span(),
            SynFnOrConst::Const(item) => item.span(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisInput {
    pub syn_repr: SynFnOrConst,
    /// The body, as built by scope initialization and carried here by the item it belongs to.
    pub body: ScopedBody,
    pub params: Parameters,
    pub impl_or_trait_params: Option<Parameters>,
    pub knowns: Knowns,
    pub type_: Type,
    // fn scope for fn, parent scope for const
    pub scope_path: ScopePath,
}

#[derive(Debug, Clone, From)]
pub enum FunctionOrConstBody {
    Function(FunctionBody),
    Const(ConstBody),
}

const MAX_ITERATIONS: usize = 64;

pub fn resolve_function_or_const(
    definitions: Definitions<'_>,
    input: &AnalysisInput,
) -> Result<FunctionOrConstBody> {
    let mut had_progress = false;
    let mut unknown_factory = UnknownFactory::new();
    let mut binding_frames = BindingFrames::new();
    let mut break_targets = Vec::new();
    let frame_kind = match &input.syn_repr {
        SynFnOrConst::Fn(_) => BindingFrameKind::Function,
        SynFnOrConst::Const(_) => BindingFrameKind::Const,
    };
    binding_frames.push_frame(frame_kind, input.scope_path.clone());
    if !input.params.current_mapping().is_empty() {
        // not analysing already instantiated function
        bail!(
            ErrorLevel::Detailed,
            "function or const is already instantiated"
        );
    }
    if let Some(impl_generics) = &input.impl_or_trait_params {
        if !impl_generics.current_mapping().is_empty() {
            // not analysing already instantiated function
            bail!(
                ErrorLevel::Detailed,
                "function or const is already instantiated"
            );
        }
    }
    let mut generated_scopes = 0;
    let mut current_type_substitutions = ParamMapping::new();
    let mut new_type_substitutions = ParamMapping::new();
    let mut locals = IndexMap::new();
    let mut closures = IndexMap::new();
    let mut details = Vec::new();
    let known_params = input
        .impl_or_trait_params
        .as_ref()
        .into_iter()
        .flat_map(|g| g.params())
        .chain(input.params.params())
        .cloned()
        .collect_vec();

    let mut context = AnalysisContext {
        definitions,
        syn_repr: &input.syn_repr,
        type_: &input.type_,
        binding_frames: &mut binding_frames,
        break_targets: &mut break_targets,
        known_params: &known_params,
        knowns: &input.knowns,
        strength: 0,
        pop_frame_on_drop: true,
        pop_break_target_on_drop: false,
        ensure_full_resolution: false,
        current_type_substitutions: &mut current_type_substitutions,
        new_type_substitutions: &mut new_type_substitutions,
        details: &mut details,
        locals: &mut locals,
        closures: &mut closures,
        scope_path: input.scope_path.clone(),
        generated_scopes: &mut generated_scopes,
        had_progress: &mut had_progress,
        defer_numeric_fallback: false,
        unknown_factory: &mut unknown_factory,
        // Building the expression tree below happens once and its errors are reported
        // directly, so it needs full detail. The resolution loop lowers this to
        // `Minimal` for its iterations.
        error_level: ErrorLevel::Detailed,
    };

    let mut arg_locals = Vec::new();
    if let SynFnOrConst::Fn(syn_repr) = &input.syn_repr {
        let fn_type = input
            .type_
            .as_fn()
            .context(ErrorLevel::Detailed, "function type must be fn")?;
        let signature = syn_repr.signature().context(
            ErrorLevel::Detailed,
            "cannot resolve closure outside of its owning body",
        )?;
        ensure!(
            signature.inputs.len() == fn_type.arguments().len(),
            ErrorLevel::Detailed,
            "argument count mismatch in signature"
        );

        for (pos, (input, type_)) in signature.inputs.iter().zip(fn_type.arguments()).enumerate() {
            match input {
                syn::FnArg::Receiver(receiver) => {
                    let self_ident = Ident::new("self", receiver.self_token.span.clone());
                    let self_binding = LocalId::new(self_ident.clone());
                    context
                        .binding_frames
                        .last_mut()?
                        .add_binding(Binding::new(self_binding.clone()));
                    context.locals.insert(self_binding.clone(), type_.clone());
                    // `self` is an argument like any other. Giving it a local of its own
                    // is what lets the body reach the receiver value by position; the
                    // binding above only exists to resolve names during analysis.
                    let syn_pattern = syn::PatIdent {
                        attrs: Vec::new(),
                        by_ref: None,
                        // `receiver.mutability` is the `mut` of `&mut self`, which the
                        // type already carries — it does not make the binding mutable.
                        mutability: None,
                        ident: self_ident,
                        subpat: None,
                    };
                    arg_locals.push(Local {
                        pattern: Pattern::new_binding(
                            self_binding,
                            type_.clone(),
                            syn_pattern,
                            context.definitions,
                        ),
                        type_ascription: Some(type_.clone()),
                        init_value: Some(LocalInitValue::Argument(pos)),
                        diverge: None,
                        span: receiver.span().into_owned(),
                    });
                }
                syn::FnArg::Typed(pat_type) => {
                    let local = Local {
                        pattern: Pattern::new((*pat_type.pat).clone(), &mut context)?,
                        type_ascription: Some(type_.clone()),
                        init_value: Some(LocalInitValue::Argument(pos)),
                        diverge: None,
                        span: pat_type.span().into_owned(),
                    };
                    arg_locals.push(local);
                }
            }
        }
    }

    // The body was built by scope initialization, with the scope of every construct inside
    // it already attached.
    let mut block_or_expr: BlockOrExpression = match &input.body {
        ScopedBody::Fn(body) => {
            let mut block = Block::new(body, &mut context)?;
            block.statements = arg_locals
                .into_iter()
                .map(Box::new)
                .map(Statement::Local)
                .chain(block.statements)
                .collect();
            block.into()
        }
        ScopedBody::Const(body) => Expression::new(body, &mut context)?.into(),
    };

    for iteration in 1..=MAX_ITERATIONS {
        *context.had_progress = false;

        // Failures are expected while iterating towards a fixpoint, and all but the last
        // one are discarded, so don't pay for messages we'll never show.
        context.error_level = ErrorLevel::Minimal;
        let result = resolve_locals_and_block(&mut block_or_expr, &mut context);

        if result.is_ok() {
            context.current_type_substitutions.clear();
            if !context.new_type_substitutions.is_empty() {
                *context.had_progress = true;
                tracing::trace!("result: {result:?}");
                tracing::trace!("-------------------\nblock: {block_or_expr:#?}");
                tracing::trace!(
                    "new_type_substitutions: {:?}",
                    context.new_type_substitutions
                );
            }
            mem::swap(
                context.current_type_substitutions,
                context.new_type_substitutions,
            );
        } else {
            context
                .current_type_substitutions
                .drain_from(context.new_type_substitutions);
        }

        if *context.had_progress {
            context.strength = 0;
        } else if context.strength == MAX_STRENGTH || iteration == MAX_ITERATIONS {
            context.ensure_full_resolution = true;
            // This error is the one that gets reported, so resolve once more to
            // collect the diagnostics we skipped above. Substitutions are only
            // updated on success, so the state is exactly what it was for the failed
            // run and this must fail the same way.
            context.error_level = ErrorLevel::Detailed;
            let result = resolve_locals_and_block(&mut block_or_expr, &mut context);
            if iteration == MAX_ITERATIONS {
                match result {
                    Ok(_) => bail!(Error::new(
                        ErrorId::BodyResolverMaxIterationsExceeded,
                        &context.syn_repr.span(),
                        format!("unable to resolve types after {MAX_ITERATIONS} iterations"),
                        "succeeded only on the last iteration",
                        ErrorLevel::Detailed
                    )),
                    Err(err) => bail!(err.with_detail(
                        &context.syn_repr.span(),
                        format!("unable to resolve types after {MAX_ITERATIONS} iterations"),
                    )),
                }
            } else {
                result?;
            }
            break;
        } else {
            context.strength += 1;
        }
    }

    tracing::trace!("resolved: {block_or_expr:#?}");
    let mut closure_fn_definitions = IndexMap::new();

    visit_mut(block_or_expr.node_mut(), &mut |node| {
        let NodeMut::Expression(expr) = node else {
            return Ok(());
        };
        let ExpressionKind::Closure(closure) = &mut expr.kind else {
            return Ok(());
        };

        // TODO: limit `locals` to only locals declared within the closure's body;
        // set up locals for closure arguments and `self` receiver;
        // replace usage of captured locals with usage of `self.<captured>`.

        let mut closure_locals = IndexMap::new();

        // First, we need to collect all locals of the closure.
        let mut collect_closure_locals = |node: Node<'_>| {
            if let Node::Pattern(pattern) = node
                && let PatternKind::NewBinding(binding) = pattern.kind()
            {
                closure_locals.insert(binding.local_id().clone(), pattern.type_.clone());
            }
            Ok(())
        };
        for argument in &closure.arguments {
            visit(Node::Pattern(argument), &mut collect_closure_locals)?;
        }
        visit(Node::Expression(&closure.body), &mut collect_closure_locals)?;

        // Next, we collect the captures - all locals that are not in the closure's locals.
        let mut captures = IndexMap::new();
        let mut max_required_capture_mode = CaptureMode::Ref;
        for (local_id, required_capture_mode) in
            expr_captures(&closure.body, context.definitions, context.knowns).into_items()
        {
            if closure_locals.contains_key(&local_id) {
                continue;
            }
            max_required_capture_mode = max(max_required_capture_mode, required_capture_mode);
            let index = captures.len();
            let final_capture_mode = if closure.move_.is_some() {
                CaptureMode::Move
            } else {
                required_capture_mode
            };
            let local_type = context
                .locals
                .get(&local_id)
                .context(ErrorLevel::Detailed, "unknown local")?;
            let captured_type = match final_capture_mode {
                CaptureMode::Ref => Type::new_ref(local_type.clone()),
                CaptureMode::RefMut => Type::new_ref_mut(local_type.clone()),
                CaptureMode::Move => local_type.clone(),
            };
            let field = FieldDefinition::new(
                Some(local_id.ident().clone()),
                captured_type,
                index,
                local_id.ident().span().clone(),
            );
            captures.insert(local_id, (final_capture_mode, field));
        }

        ensure!(
            captures.keys().map(|local| local.ident()).all_unique(),
            ErrorLevel::Detailed,
            "expected all capture names to be unique"
        );

        let closure_kind = match max_required_capture_mode {
            CaptureMode::Ref => ClosureKind::Fn,
            CaptureMode::RefMut => ClosureKind::FnMut,
            CaptureMode::Move => ClosureKind::FnOnce,
        };
        println!("closure_kind: {closure_kind:?}");

        let self_ident = Ident::new("self", closure.spans.or1_token.span.clone());
        let self_local_id = LocalId::new(self_ident.clone());
        let syn_pattern = syn::PatIdent {
            attrs: Vec::new(),
            by_ref: None,
            // `receiver.mutability` is the `mut` of `&mut self`, which the
            // type already carries — it does not make the binding mutable.
            mutability: None,
            ident: self_ident,
            subpat: None,
        };
        let closure_type = ClosureType::new(closure.scope_path.clone()).into();
        let self_arg_type = match closure_kind {
            ClosureKind::Fn => Type::new_ref(closure_type),
            ClosureKind::FnMut => Type::new_ref_mut(closure_type),
            ClosureKind::FnOnce => closure_type,
        };
        closure_locals.insert(self_local_id.clone(), self_arg_type.clone());
        let self_local = Statement::Local(Box::new(Local {
            pattern: Pattern::new_binding(
                self_local_id.clone(),
                self_arg_type.clone(),
                syn_pattern,
                context.definitions,
            ),
            type_ascription: Some(self_arg_type.clone()),
            init_value: Some(LocalInitValue::Argument(0)),
            diverge: None,
            span: closure.spans.or1_token.span.clone(),
        }));
        let mut statements = vec![self_local];

        for (pos, argument) in closure.arguments.iter().enumerate() {
            let local = Statement::Local(Box::new(Local {
                pattern: argument.clone(),
                type_ascription: Some(argument.type_.clone()),
                // Adjust index for `self` argument.
                init_value: Some(LocalInitValue::Argument(pos + 1)),
                diverge: None,
                span: argument.syn_repr.span().into_owned(),
            }));
            statements.push(local);
        }

        // Now we can create `StructDefinition` and `FunctionDefinition`.
        let struct_definition = StructDefinition::new_closure(
            closure.scope_path.clone(),
            captures
                .iter()
                .map(|(local, (_mode, field))| (local.ident().clone(), field.clone()))
                .collect(),
        );
        let closure_type = ClosureType::new(closure.scope_path.clone());
        let old = definitions
            .package_caches(closure.scope_path.package_id())?
            .closure_structs
            .lock()
            .insert(closure_type.clone(), struct_definition.clone());
        ensure!(
            old.is_none(),
            ErrorLevel::Detailed,
            "duplicate closure struct"
        );
        let fn_definition = FunctionDefinition::new_closure(
            &closure_type,
            closure_kind,
            &closure.spans,
            closure
                .arguments
                .iter()
                .map(|arg| arg.type_.clone())
                .collect(),
            closure.body.type_.clone(),
            &definitions,
        )?;
        closure_fn_definitions.insert(closure.scope_path.clone(), (closure_kind, fn_definition));
        // Replace usage of captures with `self.<capture_name>`.
        visit_mut(NodeMut::Expression(&mut closure.body), &mut |node| {
            if let NodeMut::Expression(expr) = node
                && let ExpressionKind::LocalBindingValue(kind) = &mut expr.kind
            {
                if let Some((mode, field)) = captures.get(&kind.local_id) {
                    let self_value_expr = Expression {
                        kind: LocalBindingValueExpression {
                            local_id: self_local_id.clone(),
                            span: expr.span.clone(),
                        }
                        .into(),
                        type_: closure_type.clone().into(),
                        span: expr.span.clone(),
                    };
                    let field_access = ExpressionKind::FieldAccess(FieldAccessExpression {
                        kind: Some(FieldAccessKind::Struct(struct_definition.clone())),
                        base: Box::new(match closure_kind {
                            ClosureKind::Fn | ClosureKind::FnMut => Expression {
                                kind: UnaryExpression {
                                    base: Box::new(self_value_expr),
                                    is_mutable_place: false,
                                    op: syn::UnOp::Deref(Token![*](expr.span.clone())),
                                    span: expr.span.clone(),
                                }
                                .into(),
                                type_: self_arg_type.clone(),
                                span: expr.span.clone(),
                            },
                            ClosureKind::FnOnce => self_value_expr,
                        }),
                        is_mutable_place: false,
                        member: syn::Member::Named(kind.local_id.ident().clone()),
                        base_span: expr.span.clone(),
                        span: expr.span.clone(),
                    });
                    match mode {
                        CaptureMode::Ref | CaptureMode::RefMut => {
                            expr.kind = UnaryExpression {
                                base: Box::new(Expression {
                                    kind: field_access,
                                    type_: field.type_().clone(),
                                    span: expr.span.clone(),
                                }),
                                is_mutable_place: false,
                                op: syn::UnOp::Deref(Token![*](expr.span.clone())),
                                span: expr.span.clone(),
                            }
                            .into()
                        }
                        CaptureMode::Move => {
                            expr.kind = field_access;
                        }
                    }
                }
            }
            Ok(())
        })?;

        statements.push(Statement::Expr(Box::new((*closure.body).clone()), None));

        let body = FunctionBody::new(
            closure_locals,
            closure.body.type_.clone(),
            Block {
                close_brace: closure.body.span.clone(),
                statements,
            },
            input.knowns.clone(),
            closure.spans.clone().into(),
        );
        definitions
            .package_caches(closure.scope_path.package_id())?
            .function_bodies
            .insert(closure.scope_path.clone(), body)?;

        expr.kind = ExpressionKind::StructOrVariant(StructOrVariantExpression {
            definition: struct_definition.into(),
            fields: captures
                .iter()
                .map(|(local_id, (mode, field))| {
                    let local_value = Expression {
                        kind: LocalBindingValueExpression {
                            local_id: local_id.clone(),
                            span: expr.span.clone(),
                        }
                        .into(),
                        type_: field.type_().clone(),
                        span: expr.span.clone(),
                    };
                    let field_value = match mode {
                        CaptureMode::Ref => Expression::new_reference(local_value, false),
                        CaptureMode::RefMut => Expression::new_reference(local_value, true),
                        CaptureMode::Move => local_value,
                    };
                    FieldValue {
                        value: Box::new(field_value),
                        member: syn::Member::Named(local_id.ident().clone()),
                        span: expr.span.clone(),
                    }
                })
                .collect(),
            rest: None,
            path_span: closure.spans.or1_token.span.clone(),
            span: closure.spans.full.clone(),
        });
        Ok(())
    })?;
    // Replace closure callables with function pointer callables.
    visit_mut(block_or_expr.node_mut(), &mut |node| {
        let NodeMut::Expression(expr) = node else {
            return Ok(());
        };
        let ExpressionKind::Call(call) = &mut expr.kind else {
            return Ok(());
        };
        if let Type::Closure(closure_type) = &mut call.callable.type_ {
            let (closure_kind, fn_definition) = closure_fn_definitions
                .get(closure_type.closure_scope_path())
                .context(ErrorLevel::Detailed, "missing closure fn")?;
            // TODO: &self/&mut self/self
            let new_callable = Expression {
                kind: FunctionPointerExpression::new(fn_definition.clone(), &call.callable.span)
                    .into(),
                type_: fn_definition.fn_type().clone().into(),
                span: call.callable.span.clone(),
            };

            let old_callable = mem::replace(&mut *call.callable, new_callable);
            let receiver_arg = match closure_kind {
                ClosureKind::Fn => Expression::new_reference(old_callable, false),
                ClosureKind::FnMut => Expression::new_reference(old_callable, true),
                ClosureKind::FnOnce => old_callable,
            };
            call.arguments.insert(0, receiver_arg);
        }
        Ok(())
    })?;
    drop(context);
    binding_frames.close()?;

    match &input.syn_repr {
        SynFnOrConst::Fn(syn_repr) => {
            let BlockOrExpression::Block(block) = block_or_expr else {
                bail!(ErrorLevel::Detailed, "block_or_expr kind mismatch");
            };
            let return_type = input
                .type_
                .as_fn()
                .context(ErrorLevel::Detailed, "function type must be fn")?
                .return_type()
                .clone();
            Ok(FunctionBody::new(
                locals,
                return_type,
                block,
                input.knowns.clone(),
                syn_repr.clone(),
            )
            .into())
        }
        SynFnOrConst::Const(syn_repr) => {
            let BlockOrExpression::Expression(expression) = block_or_expr else {
                bail!(ErrorLevel::Detailed, "block_or_expr kind mismatch");
            };
            Ok(ConstBody::new(locals, expression, input.knowns.clone(), syn_repr.clone()).into())
        }
    }
}

fn resolve_locals_and_block(
    block: &mut BlockOrExpression,
    context: &mut AnalysisContext<'_>,
) -> Result<()> {
    let mut results = ResultCollector::new(context.error_level, &context.syn_repr.primary_span());
    let substitution_context = SubstitutionContext::new(
        context.definitions,
        context.current_type_substitutions,
        context.knowns,
        ErrorLevel::Detailed,
    );
    for (ident, local) in &mut *context.locals {
        if let Some(new_local) = results.add_value(
            local
                .substitute_params(substitution_context)
                .or_err_span(&ident.0.span()),
        ) {
            *local = new_local;
        }
    }
    for closure in context.closures.values_mut() {
        if let Some(new_closure) = results.add_value(
            closure
                .substitute_params(substitution_context)
                .or_err_span(&closure.spans.full),
        ) {
            *closure = new_closure;
        }
    }
    let r = match block {
        BlockOrExpression::Block(block) => block.resolve(
            context,
            Some((
                context
                    .type_
                    .as_fn()
                    .context(ErrorLevel::Detailed, "function type must be fn")?
                    .return_type(),
                &context
                    .syn_repr
                    .as_fn()
                    .context(ErrorLevel::Detailed, "function repr must be fn")?
                    .return_type_span(),
            )),
        ),
        BlockOrExpression::Expression(expression) => {
            let result = expression.resolve(context);
            // A const's declared type is the type its body has to produce. Without this
            // nothing would ever compare the two.
            let declared_type = context.type_.clone();
            let (body_type, body_span) = (expression.type_.clone(), expression.span.clone());
            results.add(result);
            context.equalize_types(&body_type, &body_span, &declared_type, None)
        }
    };
    results.add(r);
    results.into()
}
