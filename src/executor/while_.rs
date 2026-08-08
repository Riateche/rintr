use {
    crate::{
        Error, ErrorId, ScopePath,
        binding::BindingFrameKind,
        executor::{
            ExecutionContext, ExpressionOutput,
            block::execute_block_inner,
            bool_value, check_type,
            control_flow::{BreakRequest, Label},
            execute_expression,
        },
        scope_path::ScopePathComponent,
        type_::{Type, TypeHint},
        value::ValueBox,
    },
    anyhow::bail,
    syn::spanned::Spanned,
};

pub fn execute_while_expression(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr_while: &syn::ExprWhile,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    // Scope for both the condition (and any binding it might introduce)
    // and the loop body.
    let new_scope_path = scope_path.join(ScopePathComponent::while_(expr_while));

    let loop_label = expr_while.label.clone().map(Label::from);
    loop {
        context
            .binding_frames
            .push_frame(BindingFrameKind::Block, new_scope_path.clone());

        let result =
            execute_while_iteration(context.reborrow(), &new_scope_path, expr_while, type_hint);
        context.binding_frames.pop_frame()?;
        match result? {
            ExpressionOutput::Value(value) => {
                // TODO: annotate last statement if possible
                check_type(
                    value,
                    &TypeHint::Exact(Type::UNIT),
                    &expr_while.body,
                    context.error_level,
                )?;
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
                        break_request.value.unwrap_or_else(ValueBox::unit),
                        type_hint,
                        expr_while,
                        context.error_level,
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
    mut context: ExecutionContext<'_, '_>,
    new_scope_path: &ScopePath,
    expr_while: &syn::ExprWhile,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let condition_value = execute_expression(
        context.reborrow(),
        new_scope_path,
        &expr_while.cond,
        &TypeHint::Exact(Type::BOOL),
    )?;

    let condition_value = match condition_value {
        ExpressionOutput::Value(value) => value,
        ExpressionOutput::Break(request) => {
            if request.label.is_none() {
                bail!(Error::new(
                    ErrorId::BreakWithoutLabelInCondition,
                    &request.span,
                    "`break` with no label in the condition of a `while` loop",
                    "unlabeled `break` in the condition of a `while` loop",
                    context.error_level,
                ));
            } else {
                // Return break request to the caller where it will be handled in the same
                // way as a break in the loop body.
                return Ok(ExpressionOutput::Break(request));
            }
        }
        ExpressionOutput::Continue(request) => {
            if request.label.is_none() {
                bail!(Error::new(
                    ErrorId::ContinueWithoutLabelInCondition,
                    &request.span,
                    "`continue` with no label in the condition of a `while` loop",
                    "unlabeled `continue` in the condition of a `while` loop",
                    context.error_level,
                ));
            } else {
                // Return continue request to the caller where it will be handled in the same
                // way as a continue in the loop body.
                return Ok(ExpressionOutput::Continue(request));
            }
        }
        ExpressionOutput::Return(request) => return Ok(ExpressionOutput::Return(request)),
    };
    let condition_value = bool_value(&condition_value, &expr_while.cond, context.error_level)?;
    if !condition_value {
        return Ok(ExpressionOutput::Break(BreakRequest {
            span: expr_while.cond.span().into_owned(),
            label: None,
            value: None,
        }));
    }

    execute_block_inner(context, new_scope_path, &expr_while.body, type_hint)
}
