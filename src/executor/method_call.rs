use {
    crate::{
        context::InterpreterContext,
        error::{Error, ErrorId, unsupported},
        executor::{ExpressionOutput, call_method, execute_expression, find_matching_method},
        pass_control_flow,
        scope_path::ScopePath,
        type_::Type,
        value::{RefMutValue, RefValue, ValueBox},
    },
    anyhow::{Context, ensure},
    syn::{ExprMethodCall, spanned::Spanned},
};

pub fn execute_method_call(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_call: &ExprMethodCall,
) -> anyhow::Result<ExpressionOutput> {
    let receiver = pass_control_flow!(execute_expression(
        context,
        scope_path,
        &expr_call.receiver,
        None
    )?);

    let Some(method) = find_matching_method(
        context,
        scope_path,
        receiver.type_().clone(),
        &expr_call.method,
        None,
    )?
    else {
        let mut diagnostics_methods = Vec::new();
        let second_output = find_matching_method(
            context,
            scope_path,
            receiver.type_().clone(),
            &expr_call.method,
            Some(&mut diagnostics_methods),
        )?;
        ensure!(
            second_output.is_none(),
            "same find operation should return None again"
        );
        let mut error = Error::single(
            ErrorId::UnresolvedName,
            &expr_call.method,
            format!(
                "no method `{}` found for {} in the current scope",
                expr_call.method,
                receiver.type_()
            ),
            "unresolved name".into(),
        );
        for (method, text) in diagnostics_methods {
            error = error.with_detail(&method.name, text);
        }
        return Err(error.into());
    };

    if method.arguments_excluding_receiver().len() != expr_call.args.len() {
        return Err(Error::single(
            ErrorId::InvalidNumberOfArguments,
            expr_call,
            format!(
                "invalid number of arguments: expected {}, provided {}",
                method.arguments_excluding_receiver().len(),
                expr_call.args.len()
            ),
            "invalid number of arguments".into(),
        )
        .into());
    }

    // TODO: actual receiver autoref/deref rules are more complicated.
    let receiver_type = method.receiver_type().context("missing receiver type")?;
    let receiver_value = match receiver_type {
        _ if receiver_type == receiver.type_() => receiver,
        Type::Ref { target } if &**target == receiver.type_() => {
            ValueBox::new(RefValue::new(&expr_call.receiver, &receiver)?)
        }
        Type::RefMut { target } if &**target == receiver.type_() => {
            ValueBox::new(RefMutValue::new(&expr_call.receiver, &receiver)?)
        }
        _ => return Err(unsupported(&expr_call.receiver, "receiver type").into()),
    };

    let mut args = vec![(expr_call.receiver.span(), receiver_value)];
    for (provided_arg, expected_arg_type) in expr_call
        .args
        .iter()
        .zip(method.arguments_excluding_receiver())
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
                    expected_arg_type,
                    value.type_()
                ),
                "type mismatch".into(),
            )
            .into());
        }
        args.push((provided_arg.span(), value));
    }

    call_method(context, expr_call, &method, args).map(ExpressionOutput::Value)
}
