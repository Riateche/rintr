use {
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result, ScopePath, bail,
        definitions::{Bounds, Knowns, ParamMapping, Parameters, SubstitutionContext},
        ensure,
        error::{ResultCollector, WithErrSpan},
        packages::Definitions,
        scoped,
        type_::Type,
        type_check::{
            Binding, BindingFrameKind, BindingFrames, Block, BlockOrExpression, FunctionBody,
            LocalId, SynFn, UnknownFactory,
            check::{self, CheckerMode, NotYetMigrated},
            closure::{desugar_closures, report_undesugared_closures},
            const_::{ConstBody, SynConst},
            context::{AnalysisContext, MAX_STRENGTH},
            expression::Expression,
            local::{Local, LocalInitValue},
            pattern::Pattern,
            statement::Statement,
        },
    },
    derive_more::From,
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, mem, sync::Arc},
    syn::{Ident, spanned::Spanned},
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
            SynFnOrConst::Const(item) => item.ident(),
        }
    }

    pub fn primary_span(&self) -> Cow<'_, Span> {
        match self {
            SynFnOrConst::Fn(item) => item.primary_span(),
            SynFnOrConst::Const(item) => item.primary_span(),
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

/// Analyse a body: infer every type in it and bind every call.
///
/// The single-pass checker in [`check`] is replacing the fixpoint loop below one construct
/// at a time. Until it covers everything, a body containing something it does not handle
/// yet is analysed by the loop instead. An error the checker reports is a real one and is
/// never retried with the loop.
pub fn resolve_function_or_const(
    definitions: Definitions<'_>,
    input: &AnalysisInput,
) -> Result<FunctionOrConstBody> {
    let mode = check::checker_mode();
    if mode == CheckerMode::Old {
        return resolve_with_fixpoint_loop(definitions, input);
    }
    match check::check_function_or_const(definitions, input)? {
        Ok(body) => Ok(body),
        Err(NotYetMigrated(construct)) => {
            if mode == CheckerMode::NewOnly {
                bail!(Error::new(
                    ErrorId::Unsupported,
                    &input.syn_repr.primary_span(),
                    format!("the new type checker does not support {construct} yet"),
                    "cannot analyse this body",
                    ErrorLevel::Detailed,
                ));
            }
            tracing::trace!("falling back to the fixpoint loop: {construct}");
            resolve_with_fixpoint_loop(definitions, input)
        }
    }
}

fn resolve_with_fixpoint_loop(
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
    ensure_not_instantiated(input)?;
    let mut generated_scopes = 0;
    let mut current_type_substitutions = ParamMapping::new();
    let mut new_type_substitutions = ParamMapping::new();
    let mut locals = IndexMap::new();
    let mut closures = IndexMap::new();
    let mut details = Vec::new();
    let all_params = all_params(input);

    let mut context = AnalysisContext {
        definitions,
        syn_repr: &input.syn_repr,
        type_: &input.type_,
        binding_frames: &mut binding_frames,
        closure_return_type: None,
        break_targets: &mut break_targets,
        break_target_min_index: 0,
        all_params: &all_params,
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

    let mut block_or_expr = build_body(input, &mut context)?;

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
        } else if context
            .current_type_substitutions
            .drain_from(context.new_type_substitutions)
        {
            // A failed pass still learns types, and the passes after it must get to use
            // them at every strength: otherwise the strength climbs past the numeric
            // fallback while the types it needs are still arriving.
            *context.had_progress = true;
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

/// A body is analysed as it was declared, with none of its generic parameters set.
pub(super) fn ensure_not_instantiated(input: &AnalysisInput) -> Result<()> {
    if !input.params.current_mapping().is_empty() {
        bail!(
            ErrorLevel::Detailed,
            "function or const is already instantiated"
        );
    }
    if let Some(impl_generics) = &input.impl_or_trait_params {
        if !impl_generics.current_mapping().is_empty() {
            bail!(
                ErrorLevel::Detailed,
                "function or const is already instantiated"
            );
        }
    }
    Ok(())
}

/// The parameters of the function being analysed (a const has none of its own) and of the
/// trait or `impl` block it belongs to, if any, with the bounds of both.
///
/// These are the parameters that are fixed while the body is analysed, and the ones a
/// desugared closure struct is generic over.
pub(super) fn all_params(input: &AnalysisInput) -> Parameters {
    let mut all_bounds = input
        .impl_or_trait_params
        .as_ref()
        .map_or_else(Bounds::empty, |params| params.bounds().clone());
    all_bounds.append(input.params.bounds());
    Parameters::new(
        input
            .impl_or_trait_params
            .as_ref()
            .into_iter()
            .flat_map(|g| g.params())
            .chain(input.params.params())
            .cloned()
            .collect_vec(),
        all_bounds,
    )
}

/// Build the typed tree of a body, with nothing in it inferred yet: names are resolved,
/// locals are created, and `?` and `for` are desugared.
///
/// A function's arguments become `let` statements at the start of its block.
pub(super) fn build_body(
    input: &AnalysisInput,
    context: &mut AnalysisContext<'_>,
) -> Result<BlockOrExpression> {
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
                    let self_local_id = LocalId::new(self_ident.clone());
                    context
                        .binding_frames
                        .last_mut()?
                        .add_binding(Binding::new(self_local_id.clone()));
                    context.locals.insert(self_local_id.clone(), type_.clone());
                    arg_locals.push(create_self_local(
                        context.definitions,
                        self_ident,
                        self_local_id,
                        type_.clone(),
                        receiver.span().into_owned(),
                    ));
                }
                syn::FnArg::Typed(pat_type) => {
                    let local = Local {
                        pattern: Pattern::new((*pat_type.pat).clone(), context)?,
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
    Ok(match &input.body {
        ScopedBody::Fn(body) => {
            let mut block = Block::new(body, context)?;
            block.statements = arg_locals
                .into_iter()
                .map(Box::new)
                .map(Statement::Local)
                .chain(block.statements)
                .collect();
            block.into()
        }
        ScopedBody::Const(body) => Expression::new(body, context)?.into(),
    })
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
    results.add(desugar_closures(context, block));
    // `ensure_full_resolution` means the loop has given up, so no later pass will desugar
    // what is left. Reporting it only when nothing else failed: a closure stays undesugared
    // because of something, and that something is the error already being reported.
    if context.ensure_full_resolution && !results.has_errors() {
        results.add(report_undesugared_closures(block));
    }
    results.into()
}

pub fn create_self_local(
    definitions: Definitions<'_>,
    self_ident: Ident,
    self_local_id: LocalId,
    self_arg_type: Type,
    span: Span,
) -> Local {
    // `self` is an argument like any other. Giving it a local of its own
    // is what lets the body reach the receiver value by position; the
    // binding above only exists to resolve names during analysis.
    // `receiver.mutability` is the `mut` of `&mut self`, which the
    // type already carries — it does not make the binding mutable.
    create_argument_local(
        definitions,
        self_ident,
        self_local_id,
        self_arg_type,
        0,
        span,
    )
}

/// A `Local` binding the argument at `position` to a plain, immutable `local_id`.
pub fn create_argument_local(
    definitions: Definitions<'_>,
    ident: Ident,
    local_id: LocalId,
    type_: Type,
    position: usize,
    span: Span,
) -> Local {
    let syn_pattern = syn::PatIdent {
        attrs: Vec::new(),
        by_ref: None,
        mutability: None,
        ident,
        subpat: None,
    };
    Local {
        pattern: Pattern::new_binding(local_id, type_.clone(), syn_pattern, definitions),
        type_ascription: Some(type_),
        init_value: Some(LocalInitValue::Argument(position)),
        diverge: None,
        span,
    }
}
