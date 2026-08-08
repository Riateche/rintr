use {
    crate::{
        bail1,
        context::InterpreterContext,
        definitions::{ImplItemDefinition, MethodDefinition},
        ensure1,
        error::{Context1, Error, ErrorId, ErrorLevel, Result, unsupported},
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

    let Some(method) = find_matching_method(
        context.interpreter,
        scope_path,
        receiver.type_().clone(),
        &expr_call.method,
        None,
        context.error_level,
    )?
    else {
        let mut error = Error::new(
            ErrorId::UnresolvedName,
            &expr_call.method,
            format!(
                "no method `{}` found for {} in the current scope",
                expr_call.method,
                receiver.type_().description_for_error()
            ),
            "unresolved name",
            context.error_level,
        );
        if context.error_level == ErrorLevel::Minimal {
            // Nobody will read the details; skip the second search.
            bail1!(error);
        }
        let second_output = find_matching_method(
            context.interpreter,
            scope_path,
            receiver.type_().clone(),
            &expr_call.method,
            Some(&mut error),
            context.error_level,
        )?;
        ensure1!(
            second_output.is_none(),
            context.error_level,
            "same find operation should return None again"
        );
        bail1!(error);
    };

    if method.arguments_excluding_receiver().len() != expr_call.args.len() {
        bail1!(Error::new(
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
        .context1(context.error_level, "missing receiver type")?;
    let receiver_value = match receiver_type {
        _ if receiver_type == receiver.type_() => receiver,
        Type::Ref { target } if &**target == receiver.type_() => {
            ValueBox::new(RefValue::new(&expr_call.receiver, &receiver)?)
        }
        Type::RefMut { target } if &**target == receiver.type_() => {
            ValueBox::new(RefMutValue::new(&expr_call.receiver, &receiver)?)
        }
        _ => bail1!(unsupported(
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
    receiver_type: Type,
    method_name: &Ident,
    diagnostics: Option<&mut Error>,
    error_level: ErrorLevel,
) -> Result<Option<MethodDefinition>> {
    let Some(item) = context.scopes.associated_item(AssociatedItemQuery {
        ctx: context,
        self_type: &receiver_type,
        ident: method_name,
        only_methods_with_receiver: true,
        only_in_scope: true,
        from_scope_path,
        diagnostics,
        namespace: None,
        error_level,
    })?
    else {
        return Ok(None);
    };
    let method = match item {
        ImplItemDefinition::Method(method) => method,
        ImplItemDefinition::Const(_) => bail1!(error_level, "requested method, got const"),
        ImplItemDefinition::Type(..) => bail1!(error_level, "requested method, got type"),
    };
    Ok(Some(method))
}
