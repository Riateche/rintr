use {
    crate::{
        binding::{Binding, BindingFrameKind},
        context::InterpreterContext,
        error::unsupported,
        executor::{
            ExpressionOutput, check_type, execute_expression, macro_::execute_macro,
            register_items, register_methods,
        },
        pass_control_flow,
        scope::{ScopePath, ScopePathComponent, UnnamedScopeId},
        type_::Type,
        value::ValueBox,
    },
    syn::{Block, ExprBlock},
};

/// Execute a block without changing scope path or binding frames.
/// Assumes that the new binding frame for this block has already been added
/// and that scope path corresponds to this block.
pub fn execute_block_inner(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    block: &Block,
    expected_type: Option<&Type>,
) -> anyhow::Result<ExpressionOutput> {
    let items = block.stmts.iter().filter_map(|stmt| match stmt {
        syn::Stmt::Item(item) => Some(item),
        _ => None,
    });
    register_items(context, scope_path, items.clone())?;
    register_methods(context, scope_path, items)?;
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
                            context, scope_path, &init.expr, None
                        )?);
                        context
                            .binding_frames
                            .last_mut()?
                            .add_binding(Binding::new(pat_ident.ident.clone(), value));
                    }
                    pat => {
                        return Err(unsupported(pat, "non-ident binding pattern").into());
                    }
                }
                ValueBox::new(())
            }
            syn::Stmt::Expr(expr, semi) => {
                let value = pass_control_flow!(execute_expression(
                    context,
                    scope_path,
                    expr,
                    expected_type.filter(|_| is_last && semi.is_none()),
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
                    expected_type.filter(|_| is_last && stmt_macro.semi_token.is_none()),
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
        if is_last {
            return check_type(value, expected_type, block).map(ExpressionOutput::Value);
        }
    }
    // Only reachable if the block is empty.
    check_type(ValueBox::new(()), expected_type, block).map(ExpressionOutput::Value)
}

pub fn execute_block(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    block: &Block,
    expected_type: Option<&Type>,
) -> anyhow::Result<ExpressionOutput> {
    let new_scope_path = context.scopes.add_if_needed(
        scope_path,
        ScopePathComponent::Block(UnnamedScopeId::from_spanned(block)),
        block,
    )?;

    context
        .binding_frames
        .push_frame(BindingFrameKind::Block, new_scope_path.clone());
    let result = execute_block_inner(context, &new_scope_path, block, expected_type);
    context.binding_frames.pop_frame()?;
    result
}

pub fn execute_block_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_block: &ExprBlock,
    expected_type: Option<&Type>,
) -> anyhow::Result<ExpressionOutput> {
    if let Some(label) = &expr_block.label {
        return Err(unsupported(&label, "labeled blocks").into());
    }
    if let Some(attr) = expr_block.attrs.first() {
        return Err(unsupported(attr, "attributes on blocks").into());
    }
    execute_block(context, scope_path, &expr_block.block, expected_type)
}
