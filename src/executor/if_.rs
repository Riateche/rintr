use {
    crate::{
        context::InterpreterContext,
        error::{Error, ErrorId},
        executor::{ExpressionOutput, block::execute_block, check_type, execute_expression},
        pass_control_flow,
        scope::ScopePath,
        type_::Type,
        value::ValueBox,
    },
    syn::{Expr, ExprIf},
};

pub fn execute_if_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_if: &ExprIf,
    expected_type: Option<&Type>,
) -> anyhow::Result<ExpressionOutput> {
    let condition = pass_control_flow!(execute_expression(
        context,
        scope_path,
        &expr_if.cond,
        Some(&Type::Bool)
    )?);
    let Some(condition_value) =
        condition.with(&expr_if.cond, |value| value.downcast_ref::<bool>().copied())?
    else {
        return Err(Error::single(
            ErrorId::TypeMismatch,
            &expr_if.cond,
            format!(
                "type mismatch: expected {}, provided {}",
                Type::Bool,
                condition.type_()
            ),
            "type mismatch".into(),
        )
        .into());
    };
    let value = if condition_value {
        let then_value = pass_control_flow!(execute_block(
            context,
            scope_path,
            &expr_if.then_branch,
            expected_type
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
                    expected_type
                )?)
            }
            Expr::If(expr_if) => {
                pass_control_flow!(execute_if_expression(
                    context,
                    scope_path,
                    expr_if,
                    expected_type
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
    check_type(value, expected_type, expr_if).map(ExpressionOutput::Value)
}
