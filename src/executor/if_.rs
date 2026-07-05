use {
    crate::{
        context::InterpreterContext,
        error::{Error, ErrorId},
        executor::{
            ExpressionOutput, block::execute_block, bool_value, check_type, execute_expression,
        },
        pass_control_flow,
        scope_path::ScopePath,
        type_::{Type, TypeHint},
        value::ValueBox,
    },
    syn::{Expr, ExprIf},
};

pub fn execute_if_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_if: &ExprIf,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let condition = pass_control_flow!(execute_expression(
        context,
        scope_path,
        &expr_if.cond,
        &TypeHint::Exact(Type::Bool)
    )?);
    let condition_value = bool_value(&condition, &expr_if.cond)?;
    let value = if condition_value {
        let then_value = pass_control_flow!(execute_block(
            context,
            scope_path,
            &expr_if.then_branch,
            type_hint
        )?);
        if expr_if.else_branch.is_none() && then_value.type_() != &Type::Unit {
            return Err(Error::single(
                ErrorId::TypeMismatch,
                &expr_if.then_branch,
                format!(
                    "type mismatch: expected {}, provided {}",
                    Type::Unit,
                    then_value.type_()
                ),
                "type mismatch".into(),
            )
            .into());
        }
        then_value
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
