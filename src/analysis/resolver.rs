use {
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result, ScopePath,
        analysis::{
            Block, BlockOrExpression, FunctionBody, LocalBindingIdent, SynFn,
            const_::{ConstBody, SynConst},
            context::{AnalysisContext, MAX_STRENGTH},
            expression::Expression,
            local::{Local, LocalInitValue},
            pattern::Pattern,
            populate_stack_space,
            statement::Statement,
        },
        bail,
        binding::{Binding, BindingFrameKind, BindingFrames},
        context::InterpreterContext,
        definitions::TypeParameters,
        ensure,
        error::ResultCollector,
        type_::Type,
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
    Fn(#[serde(with = "serde_rc")] Arc<SynFn>),
    Const(#[serde(with = "serde_rc")] Arc<SynConst>),
}

impl SynFnOrConst {
    pub fn ident(&self) -> &Ident {
        match self {
            SynFnOrConst::Fn(item) => item.ident(),
            SynFnOrConst::Const(item) => item.ident(),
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
    pub generics: TypeParameters,
    pub impl_or_trait_generics: Option<TypeParameters>,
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
    context: &InterpreterContext,
    input: &AnalysisInput,
) -> Result<FunctionOrConstBody> {
    let mut had_progress = false;
    let mut next_unknown_type_id = 1;
    let mut next_temporary_id = 1;
    let mut binding_frames = BindingFrames::new();
    let frame_kind = match &input.syn_repr {
        SynFnOrConst::Fn(_) => BindingFrameKind::Function,
        SynFnOrConst::Const(_) => BindingFrameKind::Const,
    };
    let frame = binding_frames.push_frame(frame_kind, input.scope_path.clone());
    if input.generics.current_mapping().next().is_some() {
        // not analysing already instantiated function
        bail!(
            ErrorLevel::Detailed,
            "function or const is already instantiated"
        );
    }
    frame.add_bounds(input.generics.bounds());
    if let Some(impl_generics) = &input.impl_or_trait_generics {
        if impl_generics.current_mapping().next().is_some() {
            // not analysing already instantiated function
            bail!(
                ErrorLevel::Detailed,
                "function or const is already instantiated"
            );
        }
        frame.add_bounds(impl_generics.bounds());
    }
    let mut current_type_substitutions = IndexMap::new();
    let mut new_type_substitutions = IndexMap::new();
    let mut locals = IndexMap::new();
    let mut details = Vec::new();
    let known_params = input
        .impl_or_trait_generics
        .as_ref()
        .into_iter()
        .flat_map(|g| g.params())
        .chain(input.generics.params())
        .cloned()
        .collect_vec();
    let mut output_bindings = Vec::new();

    let mut context = AnalysisContext {
        interpreter: context,
        syn_repr: &input.syn_repr,
        type_: &input.type_,
        binding_frames: &mut binding_frames,
        known_params: &known_params,
        strength: 0,
        pop_frame_on_drop: true,
        ensure_full_resolution: false,
        current_type_substitutions: &mut current_type_substitutions,
        new_type_substitutions: &mut new_type_substitutions,
        details: &mut details,
        locals: &mut locals,
        scope_path: input.scope_path.clone(),
        had_progress: &mut had_progress,
        next_unknown_type_id: &mut next_unknown_type_id,
        next_temporary_id: &mut next_temporary_id,
        // Building the expression tree below happens once and its errors are reported
        // directly, so it needs full detail. The resolution loop lowers this to
        // `Minimal` for its iterations.
        error_level: ErrorLevel::Detailed,
        output_bindings: &mut output_bindings,
    };

    let mut arg_locals = Vec::new();
    if let SynFnOrConst::Fn(syn_repr) = &input.syn_repr {
        let fn_type = input
            .type_
            .as_fn()
            .context(ErrorLevel::Detailed, "function type must be fn")?;
        let signature = syn_repr.signature();
        ensure!(
            signature.inputs.len() == fn_type.arguments().len(),
            ErrorLevel::Detailed,
            "argument count mismatch in signature"
        );

        for (pos, (input, type_)) in signature.inputs.iter().zip(fn_type.arguments()).enumerate() {
            match input {
                syn::FnArg::Receiver(receiver) => {
                    let self_ident = Ident::new("self", receiver.self_token.span.clone());
                    let self_binding = LocalBindingIdent::new(self_ident.clone());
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
                        pattern: Pattern::new_binding(self_binding, type_.clone(), syn_pattern),
                        type_ascription: Some(type_.clone()),
                        init_value: Some(LocalInitValue::Argument(pos)),
                        diverge: None,
                        syn_repr: receiver.clone().into(),
                    });
                }
                syn::FnArg::Typed(pat_type) => {
                    let local = Local {
                        pattern: Pattern::new((*pat_type.pat).clone(), &mut context)?,
                        type_ascription: Some(type_.clone()),
                        init_value: Some(LocalInitValue::Argument(pos)),
                        diverge: None,
                        syn_repr: pat_type.clone().into(),
                    };
                    arg_locals.push(local);
                }
            }
        }
    }

    let mut block_or_expr: BlockOrExpression = match &input.syn_repr {
        SynFnOrConst::Fn(item) => {
            let syn_block = item
                .block()
                .context(ErrorLevel::Detailed, "cannot analyze function without body")?;
            let mut block = Block::new(syn_block.clone(), &mut context)?;
            block.statements = arg_locals
                .into_iter()
                .map(Box::new)
                .map(Statement::Local)
                .chain(block.statements)
                .collect();
            block.into()
        }
        SynFnOrConst::Const(item) => {
            let syn_expr = item.expr().context(
                ErrorLevel::Detailed,
                "cannot analyze trait const without default value",
            )?;
            Expression::new(syn_expr.clone(), &mut context)?.into()
        }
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
                .extend(context.new_type_substitutions.drain(..));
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

    let stack_frame_size_info = populate_stack_space(
        context.interpreter,
        context.locals,
        block_or_expr.as_mut(),
        context.error_level,
    );

    let return_type = match &input.syn_repr {
        SynFnOrConst::Fn(_) => context
            .type_
            .as_fn()
            .context(ErrorLevel::Detailed, "function type must be fn")?
            .return_type()
            .clone(),
        SynFnOrConst::Const(_) => context.type_.clone(),
    };
    let return_local = context.create_temporary(input.syn_repr.ident().span().clone(), return_type);
    context.output_bindings.push((None, return_local.clone()));
    match &mut block_or_expr {
        BlockOrExpression::Block(_block) => {
            //*block = block.with_temps_and_drops(&mut context)?;
        }
        BlockOrExpression::Expression(_expression) => {
            // TODO
        }
    }

    context
        .output_bindings
        .pop()
        .context(ErrorLevel::Detailed, "output_bindings item missing")?;
    ensure!(
        context.output_bindings.is_empty(),
        ErrorLevel::Detailed,
        "output_bindings extra item"
    );

    drop(context);
    binding_frames.close()?;

    tracing::trace!("resolved: {block_or_expr:#?}");

    match &input.syn_repr {
        SynFnOrConst::Fn(syn_repr) => {
            let BlockOrExpression::Block(block) = block_or_expr else {
                bail!(ErrorLevel::Detailed, "block_or_expr kind mismatch");
            };
            Ok(FunctionBody::new(
                locals,
                return_local,
                block,
                syn_repr.clone(),
                stack_frame_size_info,
            )
            .into())
        }
        SynFnOrConst::Const(syn_repr) => {
            let BlockOrExpression::Expression(expression) = block_or_expr else {
                bail!(ErrorLevel::Detailed, "block_or_expr kind mismatch");
            };
            Ok(ConstBody::new(
                locals,
                return_local,
                expression,
                syn_repr.clone(),
                stack_frame_size_info,
            )
            .into())
        }
    }
}

fn resolve_locals_and_block(
    block: &mut BlockOrExpression,
    context: &mut AnalysisContext<'_>,
) -> Result<()> {
    let mut results = ResultCollector::new(context.error_level, context.syn_repr.ident());
    for (ident, local) in &mut *context.locals {
        if let Some(new_local) = results.add_value(local.substitute_params(
            context.interpreter,
            &ident.0.span(),
            context.current_type_substitutions,
            ErrorLevel::Detailed,
        )) {
            *local = new_local;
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
            let (body_type, body_span) = (
                expression.type_.clone(),
                expression.syn_repr.span().into_owned(),
            );
            results.add(result);
            context.equalize_types(&body_type, &body_span, &declared_type, None)
        }
    };
    results.add(r);
    results.into()
}
