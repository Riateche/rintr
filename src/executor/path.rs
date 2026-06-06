use {
    crate::{
        binding::BindingFrameKind,
        context::InterpreterContext,
        error::{Error, ErrorId, unsupported},
        name_resolver::{ResolvedPath, resolve_path},
        scope::ScopePath,
        value::{EnumValue, FnValue, ValueBox},
    },
    syn::ExprPath,
};

pub fn execute_path_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_path: &ExprPath,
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

    let resolved_path = resolve_path(context, scope_path, &expr_path.path)?;
    match resolved_path {
        ResolvedPath::Scope(scope_path) => {
            // TODO: pretty display, replace "module" with actual type of scope
            Err(Error::single(
                ErrorId::ExpectedExpression,
                &expr_path.path,
                format!("expected expression, provided module {scope_path:?}"),
                "expected expression".into(),
            )
            .into())
        }
        ResolvedPath::Type { type_, .. } => {
            // TODO: pretty display, replace "type" with actual kind of type (e.g. "enum")
            Err(Error::single(
                ErrorId::ExpectedExpression,
                &expr_path.path,
                format!("expected expression, provided {}", type_),
                "expected expression".into(),
            )
            .into())
        }
        ResolvedPath::Trait(trait_) => Err(Error::single(
            ErrorId::ExpectedExpression,
            &expr_path.path,
            format!(
                "expected expression, provided trait {}",
                trait_.syn_item.ident
            ),
            "expected expression".into(),
        )
        .into()),
        ResolvedPath::EnumVariant {
            scope_path: _,
            type_,
            variant,
        } => Ok(ValueBox::new(EnumValue {
            type_: type_.clone(),
            variant: variant.clone(),
        })),
        ResolvedPath::Function { definition } => Ok(ValueBox::new(FnValue(definition))),
    }
}
