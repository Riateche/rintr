use {
    crate::{
        binding::BindingFrameKind, context::InterpreterContext, error::unsupported,
        name_resolver::resolve_path_as_value, scope_path::ScopePath, type_::TypeHint,
        value::ValueBox,
    },
    syn::ExprPath,
};

pub fn execute_path_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_path: &ExprPath,
    type_hint: &TypeHint,
) -> anyhow::Result<ValueBox> {
    if expr_path.qself.is_some() {
        return Err(unsupported(expr_path, "qualified paths").into());
    }
    if expr_path.path.segments.len() == 1 {
        let segment = &expr_path.path.segments[0];
        if !matches!(segment.arguments, syn::PathArguments::None) {
            return Err(unsupported(&segment.arguments, "path arguments").into());
        }
        let ident = &segment.ident;

        // Start searching from the most recent frame.
        let mut frames = context.binding_frames.iter().rev();
        let binding = loop {
            let Some(frame) = frames.next() else {
                break None;
            };
            // Start searching from the most recent binding
            // (it matters for shadowed bindings).
            if let Some(binding) = frame.bindings().iter().rev().find(|b| b.ident() == ident) {
                break Some(binding);
            }
            // TODO: disallow using variables outside current functions, but allow consts.
            if frame.kind() == BindingFrameKind::Function {
                break None;
            }
        };
        if let Some(binding) = binding {
            // TODO: handle place expressions and move semantics
            return Ok(binding.value().clone_handle());
        }
    }

    resolve_path_as_value(context, scope_path, &expr_path.path, type_hint)
}
