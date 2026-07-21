use {
    crate::{
        binding::{Binding, BindingFrameKind},
        context::InterpreterContext,
        error::unsupported,
        executor::{ExpressionOutput, check_type, execute_expression, macro_::execute_macro},
        pass_control_flow,
        scope_path::{ScopePath, ScopePathComponent},
        type_::TypeHint,
        value::ValueBox,
    },
    anyhow::bail,
    syn::{Block, ExprBlock},
};

/// Execute a block without changing scope path or binding frames.
/// Assumes that the new binding frame for this block has already been added
/// and that scope path corresponds to this block.
pub fn execute_block_inner(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    block: &Block,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let mut iter = block.stmts.iter().peekable();
    while let Some(stmt) = iter.next() {
        let is_last = iter.peek().is_none();
        let value = match stmt {
            syn::Stmt::Local(local) => {
                match &local.pat {
                    syn::Pat::Ident(pat_ident) => {
                        let init = local
                            .init
                            .as_ref()
                            .ok_or_else(|| unsupported(local, "non-initialized binding"))?;
                        let value = pass_control_flow!(execute_expression(
                            context,
                            scope_path,
                            &init.expr,
                            &TypeHint::Infer
                        )?);
                        context
                            .binding_frames
                            .last_mut()?
                            .add_binding(Binding::new(pat_ident.ident.clone(), value));
                    }
                    pat => {
                        bail!(unsupported(
                            pat,
                            format!("non-ident binding pattern: {:?}", local.pat)
                        ));
                    }
                }
                ValueBox::new(())
            }
            syn::Stmt::Expr(expr, semi) => {
                let value = pass_control_flow!(execute_expression(
                    context,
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
                    ValueBox::new(())
                }
            }
            syn::Stmt::Macro(stmt_macro) => {
                let value = pass_control_flow!(execute_macro(
                    context,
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
                    ValueBox::new(())
                }
            }
            // Handled in `register_items`.
            syn::Stmt::Item(_) => ValueBox::new(()),
        };
        // We could exit early and skip this, but in that case
        // the binding frame should be immediately destroyed by the caller.
        context.binding_frames.last_mut()?.on_end_of_statement();
        if is_last {
            return check_type(value, type_hint, block).map(ExpressionOutput::Value);
        }
    }
    // Only reachable if the block is empty.
    check_type(ValueBox::new(()), type_hint, block).map(ExpressionOutput::Value)
}

pub fn execute_block(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    block: &Block,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let new_scope_path = scope_path.join(ScopePathComponent::block(block));

    context
        .binding_frames
        .push_frame(BindingFrameKind::Block, new_scope_path.clone());
    let result = execute_block_inner(context, &new_scope_path, block, type_hint);
    context.binding_frames.pop_frame()?;
    result
}

pub fn execute_block_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_block: &ExprBlock,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    if let Some(label) = &expr_block.label {
        bail!(unsupported(&label, "labeled blocks"));
    }
    if let Some(attr) = expr_block.attrs.first() {
        bail!(unsupported(attr, "attributes on blocks"));
    }
    execute_block(context, scope_path, &expr_block.block, type_hint)
}
