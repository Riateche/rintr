use {
    crate::{
        context::InterpreterContext,
        definitions::{ImplItem, MethodDefinition},
        error::{Error, ErrorId, unsupported},
        executor::{
            ExpressionOutput, execute_expression,
            function_call::{ExecuteFunctionCallInput, execute_function_or_method_call},
        },
        pass_control_flow,
        scope_path::ScopePath,
        type_::{Type, TypeHint},
        value::{RefMutValue, RefValue, ValueBox},
    },
    anyhow::{Context, bail, ensure},
    proc_macro2::Span,
    syn::{ExprMethodCall, Ident, spanned::Spanned},
};

pub fn execute_method_call(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_call: &ExprMethodCall,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let receiver = pass_control_flow!(execute_expression(
        context,
        scope_path,
        &expr_call.receiver,
        &TypeHint::Infer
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
        let mut error = Error::new(
            ErrorId::UnresolvedName,
            &expr_call.method,
            format!(
                "no method `{}` found for {} in the current scope",
                expr_call.method,
                receiver.type_().description_for_error()
            ),
            "unresolved name",
        );
        for (span, text) in diagnostics_methods {
            error = error.with_detail(&span, text);
        }
        bail!(error);
    };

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
        ));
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
        _ => bail!(unsupported(
            &expr_call.receiver,
            &format!(
                "receiver type: declared `{}`, actual `{}`",
                receiver_type,
                receiver.type_()
            )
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
    context: &mut InterpreterContext,
    from_scope_path: &ScopePath,
    receiver_type: Type,
    method_name: &Ident,
    diagnostics_methods: Option<&mut Vec<(Span, String)>>,
) -> anyhow::Result<Option<MethodDefinition>> {
    let Some(item) = context.scopes.associated_item(
        context,
        &receiver_type,
        method_name,
        true,
        Some(from_scope_path),
        diagnostics_methods,
    )?
    else {
        return Ok(None);
    };
    let method = match item {
        ImplItem::Inherent(item) => item
            .kind
            .as_method()
            .context("not a method")?
            .resolved(context)?,
        ImplItem::Trait(item) => item
            .trait_impl
            .resolved(context)?
            .method(method_name)?
            .clone(),
        ImplItem::InstantiatedMethod(method) => method,
    };
    Ok(Some(method))
}
