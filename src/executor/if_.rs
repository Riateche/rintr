use {
    crate::{
        binding::BindingFrameKind,
        context::InterpreterContext,
        error::{Error, ErrorId},
        executor::{
            ExpressionOutput,
            block::{execute_block, execute_block_inner},
            bool_value, check_type, execute_expression,
        },
        pass_control_flow,
        scope_path::{ScopePath, ScopePathComponent},
        type_::{Type, TypeHint},
        value::ValueBox,
    },
    syn::{Expr, ExprIf},
};

fn execute_if_then(
    context: &mut InterpreterContext,
    if_then_scope_path: &ScopePath,
    expr_if: &ExprIf,
    type_hint: &TypeHint,
    condition_value: &mut bool,
) -> anyhow::Result<ExpressionOutput> {
    let condition = pass_control_flow!(execute_expression(
        context,
        if_then_scope_path,
        &expr_if.cond,
        &TypeHint::Exact(Type::Bool)
    )?);
    *condition_value = bool_value(&condition, &expr_if.cond)?;
    if !*condition_value {
        return Ok(ExpressionOutput::Value(ValueBox::new(())));
    }

    let new_type_hint = if expr_if.else_branch.is_none() {
        TypeHint::Exact(Type::Unit)
    } else {
        type_hint.clone()
    };
    let then_value = pass_control_flow!(execute_block_inner(
        context,
        if_then_scope_path,
        &expr_if.then_branch,
        &new_type_hint,
    )?);
    let then_value = check_type(then_value, &new_type_hint, &expr_if.then_branch)?;
    Ok(ExpressionOutput::Value(then_value))
}

pub fn execute_if_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_if: &ExprIf,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let if_then_scope_path = scope_path.join(ScopePathComponent::if_then(expr_if));
    let mut condition_value = false;
    context
        .binding_frames
        .push_frame(BindingFrameKind::Block, if_then_scope_path.clone());
    let if_then_output = execute_if_then(
        context,
        &if_then_scope_path,
        expr_if,
        type_hint,
        &mut condition_value,
    );
    context.binding_frames.pop_frame()?;
    let if_then_value = pass_control_flow!(if_then_output?);
    let value = if condition_value {
        if_then_value
    } else if let Some((_, else_branch)) = &expr_if.else_branch {
        match else_branch.as_ref() {
            Expr::Block(expr_block) => {
                pass_control_flow!(execute_block(
                    context,
                    scope_path,
                    &expr_block.block,
                    type_hint
                )?)
            }
            Expr::If(expr_if) => {
                pass_control_flow!(execute_if_expression(
                    context, scope_path, expr_if, type_hint
                )?)
            }
            _ => {
                return Err(Error::single(
                    ErrorId::Tokenizer,
                    else_branch,
                    "syntax error".into(),
                    "syntax error".into(),
                )
                .into());
            }
        }
    } else {
        ValueBox::new(())
    };
    check_type(value, type_hint, expr_if).map(ExpressionOutput::Value)
}
