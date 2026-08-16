use {
    super::ExpressionOutput,
    crate::{
        analysis::LocalBindingIdent,
        bail,
        binding::{Binding, BindingFrameKind},
        builtins::{BuiltinFunctionArgument, BuiltinFunctionInput},
        definitions::{FunctionDefinition, FunctionImplementation},
        error::{Context, Error, ErrorId, Result, unsupported},
        execution::{CallFrame, ExecutionContext as NewExecutionContext},
        executor::{
            ExecutionContext,
            block::execute_block_inner,
            check_type, execute_expression,
            type_inference::{InferencePoint, infer_generic_params},
        },
        pass_control_flow,
        scope_path::ScopePath,
        type_::TypeHint,
        value::{EnumValue, FieldsValueKind, FnValue, StructValue, ValueBox},
    },
    proc_macro2::Span,
    std::borrow::Cow,
    syn::{ExprCall, punctuated::Punctuated, spanned::Spanned},
};

pub fn call_function(
    mut context: ExecutionContext<'_, '_>,
    function: &FunctionDefinition,
    arguments: Vec<(Cow<'_, Span>, ValueBox)>,
    span: &Span,
) -> Result<ValueBox> {
    tracing::trace!(
        "call fn {} ({})",
        function.ident(),
        function.fn_scope_path()
    );
    if let Some(generics) = function.impl_or_trait_generics() {
        generics.ensure_all_set(span, context.error_level)?;
    }
    function
        .generics()
        .ensure_all_set(span, context.error_level)?;

    // Check the number of arguments.
    if arguments.len() != function.fn_type().arguments().len() {
        bail!(Error::new(
            ErrorId::InvalidNumberOfArguments,
            &Span::call_site(),
            format!(
                "invalid number of arguments: expected {}, provided {}",
                function.fn_type().arguments().len(),
                arguments.len()
            ),
            "invalid number of arguments",
            context.error_level,
        ));
    }

    for (arg_index, ((provided_arg_span, provided_arg), expected_arg_type)) in arguments
        .iter()
        .zip(function.fn_type().arguments())
        .enumerate()
    {
        if provided_arg.type_() != expected_arg_type {
            let arg_span = function.implementation().arg_span(arg_index)?;
            bail!(
                Error::new(
                    ErrorId::TypeMismatch,
                    &**provided_arg_span,
                    format!(
                        "type mismatch: expected `{}`, provided `{}`",
                        expected_arg_type,
                        provided_arg.type_()
                    ),
                    "type mismatch",
                    context.error_level,
                )
                .with_detail(&arg_span, "function argument declared here")
            );
        }
    }

    for ((span, provided_arg), expected_arg) in arguments.iter().zip(function.fn_type().arguments())
    {
        if provided_arg.type_() != expected_arg {
            bail!(Error::new(
                ErrorId::TypeMismatch,
                span,
                format!(
                    "type mismatch: expected `{}`, provided `{}`",
                    expected_arg.clone(),
                    provided_arg.type_()
                ),
                "type mismatch",
                context.error_level,
            ));
        }
    }

    if let Some(builtin) = function.builtin() {
        // Builtins run on the new engine's context. They only need the interpreter and
        // the error level, so a throwaway frame is enough; the old engine keeps its
        // locals in binding frames anyway.
        let mut frame = CallFrame::new();
        let input = BuiltinFunctionInput {
            generic_arguments: function.generics().values(),
            arguments: arguments
                .into_iter()
                .map(|(span, value)| BuiltinFunctionArgument { span, value })
                .collect(),
            call_span: span,
            context: NewExecutionContext {
                interpreter: context.interpreter,
                frame: &mut frame,
                error_level: context.error_level,
            },
        };
        return builtin(input);
    }

    match function.implementation() {
        FunctionImplementation::Regular(_)
        | FunctionImplementation::Associated { .. }
        | FunctionImplementation::TraitDefault { .. } => {
            let _ = function.analyzed_body(context.interpreter, context.error_level)?;

            let (sig, block) = match function.implementation() {
                FunctionImplementation::Regular(item) => (&item.sig, &*item.block),
                FunctionImplementation::Associated {
                    item,
                    impl_generics,
                    ..
                } => {
                    if !impl_generics.is_set() {
                        bail!(
                            context.error_level,
                            "attempted to call generic method without instantiating impl"
                        );
                    }
                    (&item.sig, &item.block)
                }
                FunctionImplementation::TraitDefault {
                    item,
                    trait_generics,
                    ..
                } => {
                    if !trait_generics.is_set() {
                        bail!(
                            context.error_level,
                            "attempted to call trait default method without instantiating trait"
                        );
                    }
                    (
                        &item.sig,
                        item.default.as_ref().context(
                            context.error_level,
                            "missing block in trait default method",
                        )?,
                    )
                }
                _ => unreachable!(),
            };
            // Create scope and bindings.
            let binding_frame = context
                .binding_frames
                .push_frame(BindingFrameKind::Function, function.fn_scope_path().clone());

            binding_frame.add_generics(function.generics().current_mapping());
            if let Some(impl_generics) = function.impl_or_trait_generics() {
                binding_frame.add_generics(impl_generics.current_mapping());
            }

            for (fn_arg, (_span, value)) in sig.inputs.iter().zip(arguments) {
                let ident = match fn_arg {
                    syn::FnArg::Receiver(receiver) => {
                        proc_macro2::Ident::new("self", receiver.self_token.span.clone())
                    }
                    syn::FnArg::Typed(pat_type) => match &*pat_type.pat {
                        syn::Pat::Ident(pi) => pi.ident.clone(),
                        _ => bail!(unsupported(
                            &pat_type.pat,
                            "argument pattern",
                            context.error_level
                        )),
                    },
                };

                binding_frame.add_binding(Binding::new(LocalBindingIdent::new(ident), value));
            }

            let result = execute_block_inner(
                context.reborrow(),
                function.fn_scope_path(),
                block,
                &TypeHint::Exact(function.fn_type().return_type().clone()),
            );

            context.binding_frames.pop_frame()?;
            match result? {
                ExpressionOutput::Value(value) => Ok(value),
                ExpressionOutput::Break(request) => {
                    Err(request.break_outside_loop_error(context.error_level))
                }
                ExpressionOutput::Continue(request) => {
                    Err(request.continue_outside_loop_error(context.error_level))
                }
                ExpressionOutput::Return(request) => check_type(
                    request.value.unwrap_or_else(ValueBox::unit),
                    &TypeHint::Exact(function.fn_type().return_type().clone()),
                    &request.span,
                    context.error_level,
                ),
            }
        }
        FunctionImplementation::VariantConstructor(variant) => {
            let fields = arguments.into_iter().map(|(_span, value)| value).collect();
            variant
                .enum_()
                .type_params()
                .ensure_all_set(span, context.error_level)?;
            let value = EnumValue::new_validated(variant.clone(), FieldsValueKind::Unnamed(fields));
            Ok(ValueBox::new(value))
        }
        FunctionImplementation::StructConstructor(struct_) => {
            let fields = arguments.into_iter().map(|(_span, value)| value).collect();
            struct_
                .type_params()
                .ensure_all_set(span, context.error_level)?;
            let value =
                StructValue::new_validated(struct_.clone(), FieldsValueKind::Unnamed(fields));
            Ok(ValueBox::new(value))
        }
        FunctionImplementation::NoBody(item) => {
            bail!(Error::new(
                ErrorId::Unsupported,
                &item.sig,
                format!(
                    "unsupported intrinsic function: `{}`",
                    function.fn_scope_path()
                ),
                "cannot call a function without a body",
                context.error_level,
            ));
        }
    }
}

pub fn execute_function_call(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr_call: &ExprCall,
    type_hint: &TypeHint,
) -> Result<ExpressionOutput> {
    let callable = pass_control_flow!(execute_expression(
        context.reborrow(),
        scope_path,
        &expr_call.func,
        &TypeHint::Infer
    )?);
    let definition = callable.with(&expr_call.func, |value| {
        let function = value.downcast_ref::<FnValue>().ok_or_else(|| {
            Error::new(
                ErrorId::ExpectedFunction,
                &expr_call.func,
                format!("expected function, found {}", value.type_()),
                "not a function",
                context.error_level,
            )
        })?;
        crate::error::Result::Ok(function.0.clone())
    })??;

    // Check the number of arguments.
    if expr_call.args.len() != definition.fn_type().arguments().len() {
        bail!(Error::new(
            ErrorId::InvalidNumberOfArguments,
            expr_call,
            format!(
                "invalid number of arguments: expected {}, provided {}",
                definition.fn_type().arguments().len(),
                expr_call.args.len()
            ),
            "invalid number of arguments",
            context.error_level,
        ));
    }

    execute_function_or_method_call(
        context,
        ExecuteFunctionCallInput {
            scope_path,
            definition: &definition,
            turbofish: None,
            span: &expr_call.span(),
            receiver_value: None,
            args: &expr_call.args,
            type_hint,
        },
    )
}

pub struct ExecuteFunctionCallInput<'a> {
    pub scope_path: &'a ScopePath,
    pub definition: &'a FunctionDefinition,
    // TODO: use turbofish args for methods
    #[expect(dead_code)]
    pub turbofish: Option<&'a syn::AngleBracketedGenericArguments>,
    pub span: &'a Span,
    pub receiver_value: Option<(Cow<'a, Span>, ValueBox)>,
    pub args: &'a Punctuated<syn::Expr, syn::Token![,]>,
    pub type_hint: &'a TypeHint,
}

pub fn execute_function_or_method_call(
    mut context: ExecutionContext<'_, '_>,
    input: ExecuteFunctionCallInput<'_>,
) -> Result<ExpressionOutput> {
    let ExecuteFunctionCallInput {
        scope_path,
        definition,
        turbofish: _,
        span,
        receiver_value,
        args,
        type_hint,
    } = input;
    // Evaluate arguments and check their types.
    let mut arguments = Vec::with_capacity(args.len());

    let has_generics = !definition.generics().params().is_empty()
        || definition
            .impl_or_trait_generics()
            .is_some_and(|g| !g.params().is_empty());
    let mut inference_points = Vec::new();
    if has_generics && let Some((receiver_span, receiver_value)) = &receiver_value {
        inference_points.push(InferencePoint {
            expected_type: definition
                .fn_type()
                .arguments()
                .first()
                .context(context.error_level, "missing first arg")?
                .clone(),
            provided_type: receiver_value.type_().clone(),
            span: receiver_span.clone().into_owned(),
        });
    }

    let non_receiver_arg_types = definition
        .fn_type()
        .arguments()
        .iter()
        .skip(if receiver_value.is_some() { 1 } else { 0 });

    if let Some((receiver_span, receiver_value)) = receiver_value {
        arguments.push((receiver_span, receiver_value));
    }

    for (provided_arg, expected_arg_type) in args.iter().zip(non_receiver_arg_types) {
        let value = pass_control_flow!(execute_expression(
            context.reborrow(),
            scope_path,
            provided_arg,
            &if !has_generics {
                TypeHint::Exact(expected_arg_type.clone())
            } else {
                TypeHint::Likely(expected_arg_type.clone())
            },
        )?);
        if !has_generics && value.type_() != expected_arg_type {
            bail!(Error::new(
                ErrorId::TypeMismatch,
                provided_arg,
                format!(
                    "type mismatch: expected `{}`, provided `{}`",
                    expected_arg_type.clone(),
                    value.type_()
                ),
                "type mismatch",
                context.error_level,
            ));
        }
        if has_generics {
            inference_points.push(InferencePoint {
                expected_type: expected_arg_type.clone(),
                provided_type: value.type_().clone(),
                span: provided_arg.span().into_owned(),
            });
        }
        arguments.push((provided_arg.span(), value));
    }
    if has_generics
        && let TypeHint::Exact(expected_type) | TypeHint::Likely(expected_type) = type_hint
    {
        inference_points.push(InferencePoint {
            expected_type: expected_type.clone(),
            provided_type: definition.fn_type().return_type().clone(),
            span: span.clone(),
        });
    }
    let mapping = infer_generic_params(&inference_points, context.error_level)?;
    let definition =
        definition.substitute_params(context.interpreter, span, &mapping, context.error_level)?;
    let value = call_function(context, &definition, arguments, span)?;
    Ok(ExpressionOutput::Value(value))
}
