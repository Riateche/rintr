use {
    super::ExpressionOutput,
    crate::{
        binding::{Binding, BindingFrameKind},
        context::InterpreterContext,
        definitions::{FunctionDefinition, FunctionImplementation},
        error::{Error, ErrorId, unsupported},
        executor::{
            block::execute_block_inner, check_type, execute_expression,
            type_inference::infer_generic_params,
        },
        pass_control_flow,
        scope_path::ScopePath,
        type_::TypeHint,
        value::{EnumValue, FieldsValueKind, FnValue, StructValue, ValueBox},
    },
    anyhow::bail,
    proc_macro2::Span,
    std::borrow::Cow,
    syn::{ExprCall, spanned::Spanned},
};

pub fn call_function(
    context: &mut InterpreterContext,
    function: &FunctionDefinition,
    arguments: Vec<(Cow<'_, Span>, ValueBox)>,
) -> anyhow::Result<ValueBox> {
    if !function.generics().is_empty() {
        bail!("attempted to call generic function without instantiating");
    }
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
            "wrong number of arguments",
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
                        "type mismatch: expected {}, provided {}",
                        expected_arg_type,
                        provided_arg.type_()
                    ),
                    "type mismatch",
                )
                .with_detail(&arg_span, "function argument declared here".into())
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
                    "type mismatch: expected {}, provided {}",
                    expected_arg.clone(),
                    provided_arg.type_()
                ),
                "type mismatch",
            ));
        }
    }

    if let Some(builtin) = function.builtin() {
        return builtin(&arguments);
    }

    match function.implementation() {
        FunctionImplementation::Regular(_) | FunctionImplementation::Associated { .. } => {
            let (sig, block) = match function.implementation() {
                FunctionImplementation::Regular(item) => (&item.sig, &*item.block),
                FunctionImplementation::Associated {
                    item,
                    impl_generics,
                } => {
                    if !impl_generics.is_empty() {
                        bail!("attempted to call generic method without instantiating");
                    }
                    (&item.sig, &item.block)
                }
                _ => unreachable!(),
            };
            // Create scope and bindings.
            let bindings = context
                .binding_frames
                .push_frame(BindingFrameKind::Function, function.fn_scope_path().clone());

            for (fn_arg, (_span, value)) in sig.inputs.iter().zip(arguments) {
                let ident = match fn_arg {
                    syn::FnArg::Receiver(receiver) => {
                        proc_macro2::Ident::new("self", receiver.self_token.span.clone())
                    }
                    syn::FnArg::Typed(pat_type) => match &*pat_type.pat {
                        syn::Pat::Ident(pi) => pi.ident.clone(),
                        _ => bail!(unsupported(&pat_type.pat, "argument pattern")),
                    },
                };

                bindings.add_binding(Binding::new(ident, value));
            }

            let result = execute_block_inner(
                context,
                function.fn_scope_path(),
                block,
                &TypeHint::Exact(function.fn_type().return_type().clone()),
            );

            context.binding_frames.pop_frame()?;
            match result? {
                ExpressionOutput::Value(value) => Ok(value),
                ExpressionOutput::Break(request) => Err(request.break_outside_loop_error().into()),
                ExpressionOutput::Continue(request) => {
                    Err(request.continue_outside_loop_error().into())
                }
                ExpressionOutput::Return(request) => check_type(
                    request.value.unwrap_or_else(|| ValueBox::new(())),
                    &TypeHint::Exact(function.fn_type().return_type().clone()),
                    &request.span,
                ),
            }
        }
        FunctionImplementation::VariantConstructor { variant, generics } => {
            let fields = arguments.into_iter().map(|(_span, value)| value).collect();
            let value = EnumValue::new_validated(
                variant.clone(),
                generics.clone(),
                FieldsValueKind::Unnamed(fields),
            );
            Ok(ValueBox::new(value))
        }
        FunctionImplementation::StructConstructor { struct_, generics } => {
            let fields = arguments.into_iter().map(|(_span, value)| value).collect();
            let value = StructValue::new_validated(
                struct_.clone(),
                generics.clone(),
                FieldsValueKind::Unnamed(fields),
            );
            Ok(ValueBox::new(value))
        }
    }
}

pub fn execute_function_call(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_call: &ExprCall,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let callable = pass_control_flow!(execute_expression(
        context,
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
            )
        })?;
        anyhow::Ok(function.0.clone())
    })??;

    // Check the number of arguments.
    if expr_call.args.len() != definition.fn_type().arguments().len() {
        bail!(Error::new(
            ErrorId::InvalidNumberOfArguments,
            &expr_call,
            format!(
                "invalid number of arguments: expected {}, provided {}",
                definition.fn_type().arguments().len(),
                expr_call.args.len()
            ),
            "wrong number of arguments",
        ));
    }

    // Evaluate arguments and check their types.
    let mut arguments = Vec::with_capacity(expr_call.args.len());
    let mut actual_argument_types = Vec::new();
    let has_generics = !definition.generics().is_empty() || !definition.impl_generics().is_empty();
    for (provided_arg, expected_arg_type) in
        expr_call.args.iter().zip(definition.fn_type().arguments())
    {
        let value = pass_control_flow!(execute_expression(
            context,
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
                    "type mismatch: expected {}, provided {}",
                    expected_arg_type.clone(),
                    value.type_()
                ),
                "type mismatch",
            ));
        }
        actual_argument_types.push((provided_arg.span().into_owned(), value.type_().clone()));
        arguments.push((provided_arg.span(), value));
    }
    let value = if has_generics {
        let params = infer_generic_params(
            definition.fn_type().arguments(),
            definition.fn_type().return_type(),
            &[definition.generics(), definition.impl_generics()],
            &actual_argument_types,
            &expr_call.span(),
            type_hint,
        )?;
        let new_definition = definition.instantiate(&params)?;
        call_function(context, &new_definition, arguments)?
    } else {
        call_function(context, &definition, arguments)?
    };
    Ok(ExpressionOutput::Value(value))
}
