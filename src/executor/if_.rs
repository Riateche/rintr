use {
    crate::{
        binding::BindingFrameKind,
        error::{Error, ErrorId},
        executor::{
            ExecutionContext, ExpressionOutput,
            block::{execute_block, execute_block_inner},
            bool_value, check_type, execute_expression,
        },
        pass_control_flow,
        scope_path::{ScopePath, ScopePathComponent},
        type_::{Type, TypeHint},
        value::ValueBox,
    },
    anyhow::bail,
    syn::{Expr, ExprIf},
};

fn execute_if_then(
    mut context: ExecutionContext<'_, '_>,
    if_then_scope_path: &ScopePath,
    expr_if: &ExprIf,
    type_hint: &TypeHint,
    condition_value: &mut bool,
) -> anyhow::Result<ExpressionOutput> {
    let error_level = context.error_level;
    let condition = pass_control_flow!(execute_expression(
        context.reborrow(),
        if_then_scope_path,
        &expr_if.cond,
        &TypeHint::Exact(Type::BOOL)
    )?);
    *condition_value = bool_value(&condition, &expr_if.cond, error_level)?;
    if !*condition_value {
        return Ok(ExpressionOutput::Value(ValueBox::unit()));
    }

    let new_type_hint = if expr_if.else_branch.is_none() {
        TypeHint::Exact(Type::UNIT)
    } else {
        type_hint.clone()
    };
    let then_value = pass_control_flow!(execute_block_inner(
        context,
        if_then_scope_path,
        &expr_if.then_branch,
        &new_type_hint,
    )?);
    let then_value = check_type(
        then_value,
        &new_type_hint,
        &expr_if.then_branch,
        error_level,
    )?;
    Ok(ExpressionOutput::Value(then_value))
}

pub fn execute_if_expression(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr_if: &ExprIf,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let error_level = context.error_level;
    let if_then_scope_path = scope_path.join(ScopePathComponent::if_then(expr_if));
    let mut condition_value = false;
    context
        .binding_frames
        .push_frame(BindingFrameKind::Block, if_then_scope_path.clone());
    let if_then_output = execute_if_then(
        context.reborrow(),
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
                bail!(Error::new(
                    ErrorId::Tokenizer,
                    else_branch,
                    "syntax error",
                    "syntax error",
                    context.error_level,
                ));
            }
        }
    } else {
        ValueBox::unit()
    };
    check_type(value, type_hint, expr_if, error_level).map(ExpressionOutput::Value)
}
