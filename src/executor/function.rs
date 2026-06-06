use {
    crate::{
        binding::BindingFrameKind,
        context::InterpreterContext,
        executor::block::execute_block_inner,
        scope::{ScopePath, ScopePathComponent},
        type_::Type,
        value::ValueBox,
    },
    syn::ItemFn,
};

// TODO: pass function arguments
pub fn execute_function(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    function: &ItemFn,
) -> anyhow::Result<ValueBox> {
    // TODO: add arguments to context
    let new_scope_path = context.scopes.add(
        scope_path,
        ScopePathComponent::Function((&function.sig.ident).into()),
        &function.sig.ident,
    )?;
    context
        .binding_frames
        .push_frame(BindingFrameKind::Function, new_scope_path.clone());
    // TODO: add function arguments to new frame
    let result = execute_block_inner(context, &new_scope_path, &function.block, Some(&Type::Unit));
    context.binding_frames.pop_frame()?;
    result
}
