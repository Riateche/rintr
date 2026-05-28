use {
    crate::{
        context::InterpreterContext,
        definitions::{EnumDefinition, FunctionDefinition},
        error::OldErrorKind,
        scope::{ScopePath, ScopePathComponent, TypeNamespaceItem, ValueNamespaceItem},
    },
    anyhow::{bail, ensure},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub enum ResolvedPath {
    Scope(ScopePath),
    Type {
        scope_path: ScopePath,
        type_: EnumDefinition,
    },
    EnumValue {
        scope_path: ScopePath,
        type_: EnumDefinition,
        variant: String,
    },
    Function {
        definition: FunctionDefinition,
    },
}

fn ensure_no_leading_colon(
    path: &syn::Path,
    first_segment: &syn::PathSegment,
) -> anyhow::Result<()> {
    if let Some(leading_colon) = &path.leading_colon {
        let span = leading_colon
            .span()
            .join(first_segment.ident.span())
            .unwrap_or(first_segment.ident.span());
        return Err(
            OldErrorKind::KeywordInGlobalPath(first_segment.ident.to_string())
                .with_span(&span)
                .into(),
        );
    }
    Ok(())
}

pub fn resolve_path(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<ResolvedPath> {
    let mut segments = path.segments.iter();
    let Some(first_segment) = segments.next() else {
        return Err(OldErrorKind::EmptyPath.with_span(path).into());
    };
    if !first_segment.arguments.is_none() {
        return Err(OldErrorKind::Unsupported("path arguments".into())
            .with_span(&first_segment.arguments)
            .into());
    }

    // Allowed path forms with `super`:
    // * `self::super::super::...`
    // * `super::super::...`
    // Following a regular path segment with `super` is not allowed.
    let mut super_allowed;
    let mut pos = match first_segment.ident.to_string().as_str() {
        "crate" => {
            ensure_no_leading_colon(path, first_segment)?;
            super_allowed = false;
            ResolvedPath::Scope(from_scope_path.package_root())
        }
        "self" => {
            ensure_no_leading_colon(path, first_segment)?;
            super_allowed = true;
            ResolvedPath::Scope(from_scope_path.current_module()?)
        }
        "Self" => {
            ensure_no_leading_colon(path, first_segment)?;
            #[expect(unused_assignments, reason = "unimplemented yet")]
            {
                super_allowed = false;
            }
            return Err(OldErrorKind::Unsupported("path starting with Self".into())
                .with_span(&first_segment.arguments)
                .into());
        }
        "super" => {
            ensure_no_leading_colon(path, first_segment)?;
            super_allowed = true;
            let module = from_scope_path.current_module()?;
            let parent = module
                .parent()
                .ok_or_else(|| OldErrorKind::TooManySuperInPath.with_span(first_segment))?;
            ResolvedPath::Scope(parent.current_module()?)
        }
        _ => {
            // It's a regular path segment.
            super_allowed = false;
            if path.leading_colon.is_some() {
                return Err(
                    OldErrorKind::Unsupported("reference to another crate".into())
                        .with_span(&first_segment)
                        .into(),
                );
            } else {
                let mut walker = context.scopes.walker(from_scope_path.clone());
                let pos = loop {
                    let scope = walker.current()?;
                    // TODO: search for all kinds of items:
                    // * extern crates (always visible as first segment, unless shadowed)
                    // * items brought in scope by `use`
                    // * other items, not just modules and enums
                    let new_component = ScopePathComponent::Module(first_segment.ident.clone());
                    if let Some(definition) = scope.type_namespace.get(&first_segment.ident) {
                        match definition {
                            TypeNamespaceItem::Module(_) => {
                                break Some(ResolvedPath::Scope(
                                    walker.current_path().join(new_component),
                                ));
                            }
                            TypeNamespaceItem::Enum(enum_definition) => {
                                break Some(ResolvedPath::Type {
                                    type_: enum_definition.clone(),
                                    scope_path: walker.current_path().clone(),
                                });
                            }
                        }
                    }
                    if let Some(definition) = scope.value_namespace.get(&first_segment.ident) {
                        match definition {
                            ValueNamespaceItem::EnumVariant => {
                                return Err(OldErrorKind::Unsupported(
                                    "enum variants in scope".into(),
                                )
                                .with_span(&first_segment)
                                .into());
                            }
                            ValueNamespaceItem::Function(definition) => {
                                let definition = *definition.clone();
                                break Some(ResolvedPath::Function { definition });
                            }
                        }
                    }
                    if walker.current_path().last().is_module() {
                        // Items brought in scope outside of current module are not visible inside the module.
                        break None;
                    }
                    if !walker.go_to_parent() {
                        break None;
                    }
                };
                pos.ok_or_else(|| {
                    OldErrorKind::UnresolvedNameInPath {
                        // TODO: pretty display
                        scope: format!("{:?}", from_scope_path),
                        name: first_segment.ident.to_string(),
                    }
                    .with_span(&first_segment.ident)
                })?
            }
        }
    };

    // All segments except the first one.
    for segment in segments {
        if !segment.arguments.is_none() {
            return Err(OldErrorKind::Unsupported("path arguments".into())
                .with_span(&segment.arguments)
                .into());
        }
        match segment.ident.to_string().as_str() {
            "crate" | "self" | "Self" => {
                return Err(
                    OldErrorKind::KeywordNotAtStartOfPath(segment.ident.to_string())
                        .with_span(&segment.ident)
                        .into(),
                );
            }
            "super" => {
                if super_allowed {
                    let ResolvedPath::Scope(scope) = &pos else {
                        bail!("unexpected pos while handling super: {pos:?}");
                    };
                    ensure!(
                        scope.last().is_module() || scope.last().is_package_root(),
                        "unexpected pos while handling super: {pos:?}"
                    );
                    let parent = scope.parent().ok_or_else(|| {
                        OldErrorKind::TooManySuperInPath.with_span(&segment.ident)
                    })?;
                    pos = ResolvedPath::Scope(parent.current_module()?);
                } else {
                    return Err(
                        OldErrorKind::KeywordNotAtStartOfPath(segment.ident.to_string())
                            .with_span(&segment.ident)
                            .into(),
                    );
                }
            }
            _ => {
                // It's a regular path segment.
                super_allowed = false;
                match &pos {
                    ResolvedPath::Scope(scope_path) => {
                        let scope = context.scopes.get(scope_path)?;
                        // TODO: search for all kinds of items:
                        // * items brought in scope by `use`
                        // * other items, not just modules and enums
                        let new_component = ScopePathComponent::Module(segment.ident.clone());
                        let definition =
                            scope.type_namespace.get(&segment.ident).ok_or_else(|| {
                                OldErrorKind::UnresolvedNameInPath {
                                    // TODO: pretty display
                                    scope: format!("{scope_path:?}"),
                                    name: segment.ident.to_string(),
                                }
                                .with_span(&segment.ident)
                            })?;
                        match definition {
                            TypeNamespaceItem::Module(_module_definition) => {
                                pos = ResolvedPath::Scope(scope_path.join(new_component));
                            }
                            TypeNamespaceItem::Enum(enum_definition) => {
                                pos = ResolvedPath::Type {
                                    scope_path: scope_path.clone(),
                                    type_: enum_definition.clone(),
                                };
                            }
                        }
                    }
                    ResolvedPath::Type { scope_path, type_ } => {
                        if type_.variants.contains(&segment.ident.to_string()) {
                            pos = ResolvedPath::EnumValue {
                                scope_path: scope_path.clone(),
                                type_: type_.clone(),
                                variant: segment.ident.to_string(),
                            };
                        }
                    }
                    ResolvedPath::EnumValue {
                        scope_path,
                        type_,
                        variant,
                    } => {
                        // We cannot go deeper in an enum value.
                        return Err(OldErrorKind::UnresolvedNameInPath {
                            // TODO: pretty display
                            scope: format!("{:?}::{}::{}", scope_path, type_.ident, variant),
                            name: segment.ident.to_string(),
                        }
                        .with_span(&segment.ident)
                        .into());
                    }
                    ResolvedPath::Function { definition } => {
                        // We cannot go deeper in an function definition.
                        return Err(OldErrorKind::UnresolvedNameInPath {
                            // TODO: pretty display
                            scope: format!("{:?}::{}", definition.scope, definition.ident()),
                            name: segment.ident.to_string(),
                        }
                        .with_span(&segment.ident)
                        .into());
                    }
                }
            }
        }
    }

    Ok(pos)
}
