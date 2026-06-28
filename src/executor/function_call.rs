use {
    super::ExpressionOutput,
    crate::{
        binding::{Binding, BindingFrameKind},
        context::InterpreterContext,
        definitions::{FunctionDefinition, FunctionImplementation},
        error::{Error, ErrorId, unsupported},
        executor::{block::execute_block_inner, check_type, execute_expression},
        pass_control_flow,
        scope_path::{ScopePath, ScopePathComponent},
        value::{EnumValue, FieldsValueKind, FnValue, StructValue, ValueBox},
    },
    proc_macro2::Span,
    std::borrow::Cow,
    syn::{ExprCall, spanned::Spanned},
};

pub fn call_function(
    context: &mut InterpreterContext,
    function: &FunctionDefinition,
    arguments: Vec<(Cow<'_, Span>, ValueBox)>,
) -> anyhow::Result<ValueBox> {
    // Check the number of arguments.
    if arguments.len() != function.fn_type().arguments().len() {
        return Err(Error::single(
            ErrorId::InvalidNumberOfArguments,
            &Span::call_site(),
            format!(
                "invalid number of arguments: expected {}, provided {}",
                function.fn_type().arguments().len(),
                arguments.len()
            ),
            "wrong number of arguments".into(),
        )
        .into());
    }

    for ((span, provided_arg), expected_arg) in arguments.iter().zip(function.fn_type().arguments())
    {
        if provided_arg.type_() != expected_arg {
            return Err(Error::single(
                ErrorId::TypeMismatch,
                span,
                format!(
                    "type mismatch: expected {}, provided {}",
                    expected_arg.clone(),
                    provided_arg.type_()
                ),
                "type mismatch".into(),
            )
            .into());
        }
    }

    match function.implementation() {
        FunctionImplementation::Normal(item_fn) => {
            // Create scope and bindings.
            let new_scope_path = function
                .scope_path()
                .join(ScopePathComponent::Function(function.ident().clone()));
            let bindings = context
                .binding_frames
                .push_frame(BindingFrameKind::Function, new_scope_path.clone());

            let typed_args = item_fn.sig.inputs.iter().filter_map(|a| match a {
                syn::FnArg::Receiver(_) => None,
                syn::FnArg::Typed(ta) => Some(ta),
            });

            for (fn_arg, (_span, value)) in typed_args.zip(arguments) {
                if let syn::Pat::Ident(pi) = &*fn_arg.pat {
                    bindings.add_binding(Binding::new(pi.ident.clone(), value));
                } else {
                    return Err(unsupported(fn_arg, "argument pattern type").into());
                }
            }

            let result = execute_block_inner(
                context,
                &new_scope_path,
                &item_fn.block,
                Some(function.fn_type().return_type()),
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
                    Some(function.fn_type().return_type()),
                    &request.span,
                ),
            }
        }
        FunctionImplementation::VariantConstructor(variant_definition) => {
            let fields = arguments.into_iter().map(|(_span, value)| value).collect();
            let value = EnumValue::new_validated(
                variant_definition.clone(),
                FieldsValueKind::Unnamed(fields),
            );
            Ok(ValueBox::new(value))
        }
        FunctionImplementation::StructConstructor(struct_definition) => {
            let fields = arguments.into_iter().map(|(_span, value)| value).collect();
            let value = StructValue::new_validated(
                struct_definition.clone(),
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
) -> anyhow::Result<ExpressionOutput> {
    let callable = pass_control_flow!(execute_expression(
        context,
        scope_path,
        &expr_call.func,
        None
    )?);
    let definition = callable.with(&expr_call.func, |value| {
        let function = value.downcast_ref::<FnValue>().ok_or_else(|| {
            Error::single(
                ErrorId::ExpectedFunction,
                &expr_call.func,
                format!("expected function, found {}", value.type_()),
                "not a function".into(),
            )
        })?;
        anyhow::Ok(function.0.clone())
    })??;

    // Check the number of arguments.
    if expr_call.args.len() != definition.fn_type().arguments().len() {
        return Err(Error::single(
            ErrorId::InvalidNumberOfArguments,
            &expr_call,
            format!(
                "invalid number of arguments: expected {}, provided {}",
                definition.fn_type().arguments().len(),
                expr_call.args.len()
            ),
            "wrong number of arguments".into(),
        )
        .into());
    }

    // Evaluate arguments and check their types.
    let mut arguments = Vec::with_capacity(expr_call.args.len());
    for (provided_arg, expected_arg_type) in
        expr_call.args.iter().zip(definition.fn_type().arguments())
    {
        let value = pass_control_flow!(execute_expression(
            context,
            scope_path,
            provided_arg,
            Some(expected_arg_type)
        )?);
        if value.type_() != expected_arg_type {
            return Err(Error::single(
                ErrorId::TypeMismatch,
                provided_arg,
                format!(
                    "type mismatch: expected {}, provided {}",
                    expected_arg_type.clone(),
                    value.type_()
                ),
                "type mismatch".into(),
            )
            .into());
        }
        arguments.push((provided_arg.span(), value));
    }
    call_function(context, &definition, arguments).map(ExpressionOutput::Value)
}
