//! Calling analyzed functions and evaluating analyzed consts.

use {
    crate::{
        bail,
        builtins::{BuiltinFunctionArgument, BuiltinFunctionInput},
        definitions::{ConstDefinition, FunctionDefinition, FunctionImplementation2},
        error::{Context, Error, ErrorId, Result},
        execution::{CallFrame, ExecutionContext},
        executor::ExpressionOutput,
        scopes::AssociatedItemQuery,
        type_::Type,
        value::{EnumValue, FieldsValueKind, StructValue, ValueBox},
    },
    proc_macro2::Span,
    std::borrow::Cow,
};

pub fn call_function(
    context: &mut ExecutionContext<'_, '_>,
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

    // Analysis checks call sites, so a mismatch here means the caller built the
    // argument list by hand (a builtin or an operator dispatch).
    if arguments.len() != function.fn_type().arguments().len() {
        bail!(Error::new(
            ErrorId::InvalidNumberOfArguments,
            span,
            format!(
                "invalid number of arguments: expected {}, provided {}",
                function.fn_type().arguments().len(),
                arguments.len()
            ),
            "invalid number of arguments",
            context.error_level,
        ));
    }
    for ((argument_span, argument), expected_type) in
        arguments.iter().zip(function.fn_type().arguments())
    {
        if argument.type_() != expected_type {
            bail!(Error::new(
                ErrorId::TypeMismatch,
                &**argument_span,
                format!(
                    "type mismatch: expected `{}`, provided `{}`",
                    expected_type,
                    argument.type_()
                ),
                "type mismatch",
                context.error_level,
            ));
        }
    }

    if let Some(builtin) = function.builtin() {
        let input = BuiltinFunctionInput {
            generic_arguments: function.generics().values(),
            arguments: arguments
                .into_iter()
                .map(|(span, value)| BuiltinFunctionArgument { span, value })
                .collect(),
            call_span: span,
            context: context.reborrow(),
        };
        return builtin(input);
    }

    // A call through a trait bound resolves to the trait's own declaration, which has
    // no body: the code lives in the impl for the concrete `Self`, and which impl that
    // is only becomes known once the generics are instantiated.
    let resolved;
    let function = match trait_method_implementation(context, function, &arguments)? {
        Some(implementation) => {
            resolved = implementation;
            &resolved
        }
        None => function,
    };

    match function.implementation2() {
        FunctionImplementation2::Regular(..) => {
            let body = function.analyzed_body(context.interpreter, context.error_level)?;

            // A call gets a frame of its own: analysis turned every argument into a
            // local initialized from its position, so binding them is the body's job.
            let mut frame = CallFrame::new();
            frame.set_arguments(arguments.into_iter().map(|(_span, value)| value).collect());
            let mut context = ExecutionContext {
                interpreter: context.interpreter,
                frame: &mut frame,
                error_level: context.error_level,
            };

            match body.block.execute(&mut context)? {
                ExpressionOutput::Value(value) => Ok(value),
                ExpressionOutput::Break(request) => {
                    Err(request.break_outside_loop_error(context.error_level))
                }
                ExpressionOutput::Continue(request) => {
                    Err(request.continue_outside_loop_error(context.error_level))
                }
                ExpressionOutput::Return(request) => {
                    Ok(request.value.unwrap_or_else(ValueBox::unit))
                }
            }
        }
        FunctionImplementation2::VariantConstructor(variant) => {
            let fields = arguments.into_iter().map(|(_span, value)| value).collect();
            variant
                .enum_()
                .type_params()
                .ensure_all_set(span, context.error_level)?;
            Ok(ValueBox::new(EnumValue::new_validated(
                variant.clone(),
                FieldsValueKind::Unnamed(fields),
            )))
        }
        FunctionImplementation2::StructConstructor(struct_) => {
            let fields = arguments.into_iter().map(|(_span, value)| value).collect();
            struct_
                .type_params()
                .ensure_all_set(span, context.error_level)?;
            Ok(ValueBox::new(StructValue::new_validated(
                struct_.clone(),
                FieldsValueKind::Unnamed(fields),
            )))
        }
        FunctionImplementation2::NoBody(item) => {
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

/// If `function` is a trait method declaration without a body, find the implementation
/// for the `Self` type it was instantiated with.
///
/// Returns `None` when the function has a body of its own, which is every case but a
/// call made through a trait bound.
fn trait_method_implementation(
    context: &ExecutionContext<'_, '_>,
    function: &FunctionDefinition,
    arguments: &[(Cow<'_, Span>, ValueBox)],
) -> Result<Option<FunctionDefinition>> {
    let FunctionImplementation2::Regular(input, _) = function.implementation2() else {
        return Ok(None);
    };
    if input.syn_repr.block().is_some() {
        return Ok(None);
    }

    // With a receiver, the value being called on is the most reliable source of the
    // `Self` type; without one there is only the instantiated trait parameter, of which
    // `Self` is the first.
    let has_receiver = matches!(
        input.syn_repr.signature().inputs.first(),
        Some(syn::FnArg::Receiver(_))
    );
    let self_type = if has_receiver {
        let receiver = arguments
            .first()
            .map(|(_span, value)| value.type_())
            .context(context.error_level, "method call without a receiver value")?;
        // `&self` receivers are references to `Self`, not `Self` itself.
        match (function.fn_type().arguments().first(), receiver) {
            (
                Some(Type::Ref { .. } | Type::RefMut { .. }),
                Type::Ref { target } | Type::RefMut { target },
            ) => target,
            _ => receiver,
        }
    } else {
        function
            .impl_or_trait_generics()
            .and_then(|generics| generics.values().first())
            .context(
                context.error_level,
                "trait method without a body and without a `Self` type",
            )?
    };

    // Associated functions are looked up the same way as methods here: the call site
    // was already checked, all that is left is finding the item.
    let item = context
        .interpreter
        .scopes
        .associated_item(AssociatedItemQuery {
            ctx: context.interpreter,
            self_type,
            ident: function.ident(),
            only_methods_with_receiver: has_receiver,
            only_in_scope: false,
            from_scope_path: function.fn_scope_path(),
            binding_frames: None,
            namespace: None,
            error_level: context.error_level,
        })
        .map_err(|err| {
            err.with_first_message(
                format!(
                    "no implementation of `{}` found for {}",
                    function.ident(),
                    self_type.description_for_error()
                ),
                Some("unimplemented method".into()),
            )
        })?;
    let method = item.as_method().with_context(context.error_level, || {
        format!("`{}` is not a method", function.ident())
    })?;
    Ok(Some(method.as_function().clone()))
}

pub fn evaluate_const(
    context: &mut ExecutionContext<'_, '_>,
    definition: &ConstDefinition,
    span: &Span,
) -> Result<ValueBox> {
    if let Some(generics) = definition.impl_or_trait_params() {
        generics.ensure_all_set(span, context.error_level)?;
    }
    let body = definition.analyzed_body(context.interpreter, context.error_level)?;

    let mut frame = CallFrame::new();
    let mut context = ExecutionContext {
        interpreter: context.interpreter,
        frame: &mut frame,
        error_level: context.error_level,
    };
    match body.expression.execute(&mut context)? {
        ExpressionOutput::Value(value) => Ok(value),
        ExpressionOutput::Break(request) => {
            Err(request.break_outside_loop_error(context.error_level))
        }
        ExpressionOutput::Continue(request) => {
            Err(request.continue_outside_loop_error(context.error_level))
        }
        ExpressionOutput::Return(request) => {
            Err(request.return_outside_fn_error(context.error_level))
        }
    }
}
