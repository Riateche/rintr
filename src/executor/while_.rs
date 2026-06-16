use {
    super::BreakRequest,
    crate::{
        Error, ErrorId, ScopePath,
        binding::BindingFrameKind,
        context::InterpreterContext,
        executor::{
            ExpressionOutput, Label, block::execute_block_inner, check_type, execute_expression,
        },
        scope::{ScopePathComponent, UnnamedScopeId},
        type_::Type,
        value::ValueBox,
    },
    syn::spanned::Spanned,
};

pub fn execute_while_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_while: &syn::ExprWhile,
    expected_type: Option<&Type>,
) -> anyhow::Result<ExpressionOutput> {
    // Scope for both the condition (and any binding it might introduce)
    // and the loop body.
    let new_scope_path = context.scopes.add_if_needed(
        scope_path,
        ScopePathComponent::Block(UnnamedScopeId::from_spanned(expr_while)),
        expr_while,
    )?;

    let loop_label: Option<crate::executor::Label> = expr_while.label.clone().map(Label::from);
    loop {
        context
            .binding_frames
            .push_frame(BindingFrameKind::Block, new_scope_path.clone());

        let result = execute_while_iteration(context, &new_scope_path, expr_while, expected_type);
        context.binding_frames.pop_frame()?;
        match result? {
            ExpressionOutput::Value(value) => {
                // TODO: annotate last statement if possible
                check_type(value, Some(&Type::Unit), &expr_while.body)?;
            }
            ExpressionOutput::Break(break_request) => {
                // A label was specified and it doesn't match the current loop.
                if break_request.label.as_ref().is_some_and(|break_label| {
                    loop_label
                        .as_ref()
                        .is_none_or(|loop_label| loop_label != break_label)
                }) {
                    return Ok(ExpressionOutput::Break(break_request));
                } else {
                    let value = check_type(
                        break_request.value.unwrap_or_else(|| ValueBox::new(())),
                        expected_type,
                        expr_while,
                    )?;
                    return Ok(ExpressionOutput::Value(value));
                }
            }
            ExpressionOutput::Continue(continue_request) => {
                // A label was specified and it doesn't match the current loop.
                if continue_request
                    .label
                    .as_ref()
                    .is_some_and(|continue_label| {
                        loop_label
                            .as_ref()
                            .is_none_or(|loop_label| loop_label != continue_label)
                    })
                {
                    return Ok(ExpressionOutput::Continue(continue_request));
                } else {
                    continue;
                }
            }
            ExpressionOutput::Return(value) => {
                return Ok(ExpressionOutput::Return(value));
            }
        }
    }
}

pub fn execute_while_iteration(
    context: &mut InterpreterContext,
    new_scope_path: &ScopePath,
    expr_while: &syn::ExprWhile,
    expected_type: Option<&Type>,
) -> anyhow::Result<ExpressionOutput> {
    let condition_value =
        execute_expression(context, new_scope_path, &expr_while.cond, Some(&Type::Bool))?;

    let condition_value = match condition_value {
        ExpressionOutput::Value(value) => value,
        ExpressionOutput::Break(request) => {
            if request.label.is_none() {
                return Err(Error::single(
                    ErrorId::BreakWithoutLabelInCondition,
                    &request.span,
                    "`break` with no label in the condition of a `while` loop".into(),
                    "unlabeled `break` in the condition of a `while` loop".into(),
                )
                .into());
            } else {
                // Return break request to the caller where it will be handled in the same
                // way as a break in the loop body.
                return Ok(ExpressionOutput::Break(request));
            }
        }
        ExpressionOutput::Continue(request) => {
            if request.label.is_none() {
                return Err(Error::single(
                    ErrorId::ContinueWithoutLabelInCondition,
                    &request.span,
                    "`continue` with no label in the condition of a `while` loop".into(),
                    "unlabeled `continue` in the condition of a `while` loop".into(),
                )
                .into());
            } else {
                // Return continue request to the caller where it will be handled in the same
                // way as a continue in the loop body.
                return Ok(ExpressionOutput::Continue(request));
            }
        }
        ExpressionOutput::Return(request) => return Ok(ExpressionOutput::Return(request)),
    };

    let Some(condition_value) = condition_value.with(&expr_while.cond, |value| {
        value.downcast_ref::<bool>().copied()
    })?
    else {
        return Err(Error::single(
            ErrorId::TypeMismatch,
            &expr_while.cond,
            format!(
                "type mismatch: expected {}, provided {}",
                Type::Bool,
                condition_value.type_()
            ),
            "type mismatch".into(),
        )
        .into());
    };
    if !condition_value {
        return Ok(ExpressionOutput::Break(BreakRequest {
            span: expr_while.cond.span(),
            label: None,
            value: None,
        }));
    }

    execute_block_inner(context, new_scope_path, &expr_while.body, expected_type)
}
