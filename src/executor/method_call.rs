use {
    crate::{
        bail,
        binding::BindingFrames,
        context::InterpreterContext,
        definitions::{ImplItemDefinition, MethodDefinition},
        error::{Context, Error, ErrorId, ErrorLevel, Result, unsupported},
        executor::{
            ExecutionContext, ExpressionOutput, execute_expression,
            function_call::{ExecuteFunctionCallInput, execute_function_or_method_call},
        },
        pass_control_flow,
        scope_path::ScopePath,
        scopes::AssociatedItemQuery,
        type_::{Type, TypeHint},
        value::{RefMutValue, RefValue, ValueBox},
    },
    syn::{ExprMethodCall, Ident, spanned::Spanned},
};

pub fn execute_method_call(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr_call: &ExprMethodCall,
    type_hint: &TypeHint,
) -> Result<ExpressionOutput> {
    let receiver = pass_control_flow!(execute_expression(
        context.reborrow(),
        scope_path,
        &expr_call.receiver,
        &TypeHint::Infer
    )?);

    let method = find_matching_method(
        context.interpreter,
        scope_path,
        Some(context.binding_frames),
        receiver.type_(),
        &expr_call.method,
        context.error_level,
    )?;

    if method.arguments_excluding_receiver().len() != expr_call.args.len() {
        bail!(Error::new(
            ErrorId::InvalidNumberOfArguments,
            expr_call,
            format!(
                "invalid number of arguments: expected {}, provided {}",
                method.arguments_excluding_receiver().len(),
                expr_call.args.len()
            ),
            "invalid number of arguments",
            context.error_level,
        ));
    }

    // TODO: actual receiver autoref/deref rules are more complicated.
    let receiver_type = method
        .receiver_type()
        .context(context.error_level, "missing receiver type")?;
    let receiver_value = match receiver_type {
        _ if receiver_type == receiver.type_() => receiver,
        Type::Ref { target } if &**target == receiver.type_() => {
            ValueBox::new(RefValue::new(&expr_call.receiver, &receiver)?)
        }
        Type::RefMut { target } if &**target == receiver.type_() => {
            ValueBox::new(RefMutValue::new(&expr_call.receiver, &receiver)?)
        }
        _ => bail!(unsupported(
            &expr_call.receiver,
            format!(
                "receiver type: declared `{}`, actual `{}`",
                receiver_type,
                receiver.type_()
            ),
            context.error_level
        )),
    };

    execute_function_or_method_call(
        context,
        ExecuteFunctionCallInput {
            scope_path,
            definition: method.as_function(),
            turbofish: expr_call.turbofish.as_ref(),
            span: &expr_call.span(),
            receiver_value: Some((expr_call.receiver.span(), receiver_value)),
            args: &expr_call.args,
            type_hint,
        },
    )
}

pub fn find_matching_method(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    binding_frames: Option<&BindingFrames>,
    receiver_type: &Type,
    method_name: &Ident,
    error_level: ErrorLevel,
) -> Result<MethodDefinition> {
    match find_matching_method_inner(
        context,
        from_scope_path,
        binding_frames,
        receiver_type,
        method_name,
        ErrorLevel::Minimal,
    ) {
        Ok(method) => Ok(method),
        Err(error) => {
            match error_level {
                ErrorLevel::Minimal => {
                    // Nobody will read the details; skip the second search.
                    bail!(error);
                }
                ErrorLevel::Detailed => {
                    let Err(error) = find_matching_method_inner(
                        context,
                        from_scope_path,
                        binding_frames,
                        receiver_type,
                        method_name,
                        error_level,
                    ) else {
                        bail!(error_level, "same find operation should return None again");
                    };

                    bail!(error.with_first_message(
                        format!(
                            "no method `{}` found for {} in the current scope",
                            method_name,
                            receiver_type.description_for_error()
                        ),
                        Some("unresolved name".into())
                    ));
                }
            }
        }
    }
}

fn find_matching_method_inner(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    binding_frames: Option<&BindingFrames>,
    receiver_type: &Type,
    method_name: &Ident,
    error_level: ErrorLevel,
) -> Result<MethodDefinition> {
    let item = context.scopes.associated_item(AssociatedItemQuery {
        ctx: context,
        self_type: receiver_type,
        ident: method_name,
        only_methods_with_receiver: true,
        only_in_scope: true,
        from_scope_path,
        binding_frames,
        namespace: None,
        error_level,
    })?;
    let method = match item {
        ImplItemDefinition::Method(method) => method,
        ImplItemDefinition::Const(_) => bail!(error_level, "requested method, got const"),
        ImplItemDefinition::Type(..) => bail!(error_level, "requested method, got type"),
    };
    Ok(method)
}
