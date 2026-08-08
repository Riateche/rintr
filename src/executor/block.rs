use {
    crate::{
        Error, ErrorId,
        binding::BindingFrameKind,
        error::unsupported,
        executor::{
            ExecutionContext, ExpressionOutput, check_type, execute_expression,
            macro_::execute_macro, match_::try_match,
        },
        pass_control_flow,
        scope_path::{ScopePath, ScopePathComponent},
        type_::{Type, TypeHint},
        value::ValueBox,
    },
    anyhow::bail,
    syn::{Block, ExprBlock},
};

/// Execute a block without changing scope path or binding frames.
/// Assumes that the new binding frame for this block has already been added
/// and that scope path corresponds to this block.
pub fn execute_block_inner(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    block: &Block,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let mut iter = block.stmts.iter().peekable();
    while let Some(stmt) = iter.next() {
        let is_last = iter.peek().is_none();
        let value = match stmt {
            syn::Stmt::Local(local) => {
                let init = local.init.as_ref().ok_or_else(|| {
                    unsupported(local, "non-initialized binding", context.error_level)
                })?;
                let init_value = pass_control_flow!(execute_expression(
                    context.reborrow(),
                    scope_path,
                    &init.expr,
                    &TypeHint::Infer
                )?);
                match try_match(
                    context.reborrow(),
                    scope_path,
                    &init_value,
                    &init.expr,
                    &local.pat,
                )? {
                    Some(vars) => {
                        context.binding_frames.last_mut()?.add_bindings(vars);
                    }
                    None => {
                        let (_else, diverge) = init.diverge.as_ref().ok_or_else(|| {
                            Error::new(
                                ErrorId::NonExhaustivePatterns,
                                &local.pat,
                                "refutable pattern in local binding",
                                "provided value did not match the pattern",
                                context.error_level,
                            )
                        })?;
                        let non_diverged_value = pass_control_flow!(execute_expression(
                            context.reborrow(),
                            scope_path,
                            diverge,
                            &TypeHint::Exact(Type::Never)
                        )?);
                        bail!(Error::new(
                            ErrorId::NonDivergingElse,
                            &local.pat,
                            "`else` clause of `let...else` does not diverge",
                            format!(
                                "expected `!`, found {}",
                                non_diverged_value.type_().description_for_error()
                            ),
                            context.error_level,
                        ));
                    }
                }
                ValueBox::unit()
            }
            syn::Stmt::Expr(expr, semi) => {
                let value = pass_control_flow!(execute_expression(
                    context.reborrow(),
                    scope_path,
                    expr,
                    if is_last && semi.is_none() {
                        type_hint
                    } else {
                        &TypeHint::Infer
                    },
                )?);
                if semi.is_none() {
                    value
                } else {
                    ValueBox::unit()
                }
            }
            syn::Stmt::Macro(stmt_macro) => {
                let value = pass_control_flow!(execute_macro(
                    context.reborrow(),
                    scope_path,
                    &stmt_macro.mac,
                    if is_last && stmt_macro.semi_token.is_none() {
                        type_hint
                    } else {
                        &TypeHint::Infer
                    },
                )?);
                if stmt_macro.semi_token.is_none() {
                    value
                } else {
                    ValueBox::unit()
                }
            }
            // Handled in `register_items`.
            syn::Stmt::Item(_) => ValueBox::unit(),
        };
        // We could exit early and skip this, but in that case
        // the binding frame should be immediately destroyed by the caller.
        context.binding_frames.last_mut()?.on_end_of_statement();
        if is_last {
            return check_type(value, type_hint, block, context.error_level)
                .map(ExpressionOutput::Value);
        }
    }
    // Only reachable if the block is empty.
    check_type(ValueBox::unit(), type_hint, block, context.error_level).map(ExpressionOutput::Value)
}

pub fn execute_block(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    block: &Block,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let new_scope_path = scope_path.join(ScopePathComponent::block(block));

    context
        .binding_frames
        .push_frame(BindingFrameKind::Block, new_scope_path.clone());
    let result = execute_block_inner(context.reborrow(), &new_scope_path, block, type_hint);
    context.binding_frames.pop_frame()?;
    result
}

pub fn execute_block_expression(
    context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr_block: &ExprBlock,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    if let Some(label) = &expr_block.label {
        bail!(unsupported(&label, "labeled blocks", context.error_level));
    }
    if let Some(attr) = expr_block.attrs.first() {
        bail!(unsupported(
            attr,
            "attributes on blocks",
            context.error_level
        ));
    }
    execute_block(context, scope_path, &expr_block.block, type_hint)
}
