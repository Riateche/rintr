use {
    crate::{
        context::InterpreterContext,
        definitions::{EnumDefinition, FunctionDefinition},
        error::{Error, ErrorId, unsupported},
        scope::{ScopePath, ScopePathComponent, TypeNamespaceItem, ValueNamespaceItem},
        trait_::TraitDefinition,
        type_::Type,
    },
    anyhow::{Context, bail, ensure},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
#[expect(clippy::large_enum_variant)] // TODO: fix
pub enum ResolvedPath {
    Scope(ScopePath),
    Type {
        /// Absent if this is a built-in type.
        scope_path: Option<ScopePath>,
        type_: Type,
    },
    Trait(TraitDefinition),
    EnumVariant {
        scope_path: ScopePath,
        type_: EnumDefinition,
        variant: String,
    },
    Function {
        definition: FunctionDefinition,
    },
}

impl ResolvedPath {
    pub fn description_for_error(&self) -> String {
        match self {
            ResolvedPath::Scope(scope_path) => format!("module `{scope_path}`"),
            ResolvedPath::Type { type_, .. } => format!("{type_}"),
            ResolvedPath::Trait(trait_) => format!("trait `{}`", trait_.syn_item.ident),
            ResolvedPath::EnumVariant {
                scope_path,
                type_,
                variant,
            } => format!(
                "enum variant `{}::{}::{}`",
                scope_path, type_.ident, variant
            ),
            ResolvedPath::Function { definition } => {
                format!("function `{}`", definition.syn_item.sig.ident)
            }
        }
    }
}

fn primitive_type(type_: Type) -> ResolvedPath {
    ResolvedPath::Type {
        scope_path: None,
        type_,
    }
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
        return Err(Error::single(
            ErrorId::KeywordInGlobalPath,
            &span,
            format!("global paths cannot start with `{}`", first_segment.ident),
            "invalid path".into(),
        )
        .into());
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
        return Err(Error::single(
            ErrorId::EmptyPath,
            path,
            "path must contain at least one segment".into(),
            "empty path".into(),
        )
        .into());
    };
    if !first_segment.arguments.is_none() {
        return Err(unsupported(&first_segment.arguments, "path arguments").into());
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
            ResolvedPath::Scope(from_scope_path.current_module_or_root())
        }
        "Self" => {
            ensure_no_leading_colon(path, first_segment)?;
            #[expect(unused_assignments, reason = "unimplemented yet")]
            {
                super_allowed = false;
            }
            return Err(unsupported(&first_segment.arguments, "path starting with Self").into());
        }
        "super" => {
            ensure_no_leading_colon(path, first_segment)?;
            super_allowed = true;
            let module = from_scope_path.current_module_or_root();
            let parent = module.parent().ok_or_else(|| {
                Error::single(
                    ErrorId::TooManySuperInPath,
                    first_segment,
                    "too many leading `super` keywords".into(),
                    "too many `super`".into(),
                )
            })?;
            ResolvedPath::Scope(parent.current_module_or_root())
        }
        _ => {
            // It's a regular path segment.
            super_allowed = false;
            if path.leading_colon.is_some() {
                return Err(unsupported(&first_segment, "reference to another crate").into());
            } else {
                let mut walker = context.scopes.walker(from_scope_path.clone());
                let pos = loop {
                    let scope = walker.current()?;
                    // TODO: search for all kinds of items:
                    // * extern crates (always visible as first segment, unless shadowed)
                    // * items brought in scope by `use`
                    // * other items, not just modules and enums
                    let new_component = ScopePathComponent::Module((&first_segment.ident).into());
                    if let Some(definition) = scope.type_namespace.get(&first_segment.ident) {
                        match definition {
                            TypeNamespaceItem::Module(_) => {
                                break Some(ResolvedPath::Scope(
                                    walker.current_path().join(new_component),
                                ));
                            }
                            TypeNamespaceItem::Enum(enum_definition) => {
                                break Some(ResolvedPath::Type {
                                    type_: Type::Enum(enum_definition.clone()),
                                    scope_path: Some(walker.current_path().clone()),
                                });
                            }
                            TypeNamespaceItem::Struct(struct_definition) => {
                                break Some(ResolvedPath::Type {
                                    type_: Type::Struct(struct_definition.clone()),
                                    scope_path: Some(walker.current_path().clone()),
                                });
                            }
                            TypeNamespaceItem::Trait(trait_declaration) => {
                                break Some(ResolvedPath::Trait(trait_declaration.clone()));
                            }
                        }
                    }
                    if let Some(definition) = scope.value_namespace.get(&first_segment.ident) {
                        match definition {
                            ValueNamespaceItem::EnumVariant => {
                                return Err(
                                    unsupported(&first_segment, "enum variants in scope").into()
                                );
                            }
                            ValueNamespaceItem::Function(definition) => {
                                let definition = *definition.clone();
                                break Some(ResolvedPath::Function { definition });
                            }
                        }
                    }
                    if walker.current_path().is_module() {
                        // Items brought in scope outside of current module are not visible inside the module.
                        break None;
                    }
                    if !walker.go_to_parent() {
                        break None;
                    }
                };
                if let Some(pos) = pos {
                    pos
                } else {
                    // No matching item in scope. Check against prelude items:
                    match first_segment.ident.to_string().as_str() {
                        "bool" => primitive_type(Type::Bool),
                        "char" => primitive_type(Type::Char),
                        "i8" => primitive_type(Type::I8),
                        "i16" => primitive_type(Type::I16),
                        "i32" => primitive_type(Type::I32),
                        "i64" => primitive_type(Type::I64),
                        "i128" => primitive_type(Type::I128),
                        "isize" => primitive_type(Type::ISize),
                        "u8" => primitive_type(Type::U8),
                        "u16" => primitive_type(Type::U16),
                        "u32" => primitive_type(Type::U32),
                        "u64" => primitive_type(Type::U64),
                        "u128" => primitive_type(Type::U128),
                        "usize" => primitive_type(Type::USize),
                        "f32" => primitive_type(Type::F32),
                        "f64" => primitive_type(Type::F64),
                        _ => {
                            return Err(Error::single(
                                ErrorId::UnresolvedNameInPath,
                                &first_segment.ident,
                                format!(
                                    "cannot find `{}` in `{:?}`",
                                    first_segment.ident, from_scope_path
                                ),
                                "not found".into(),
                            )
                            .into());
                        }
                    }
                }
            }
        }
    };

    // All segments except the first one.
    for segment in segments {
        if !segment.arguments.is_none() {
            return Err(unsupported(&segment.arguments, "path arguments").into());
        }
        match segment.ident.to_string().as_str() {
            "crate" | "self" | "Self" => {
                return Err(Error::single(
                    ErrorId::KeywordNotAtStartOfPath,
                    &segment.ident,
                    format!(
                        "`{}` in paths can only be used in start position",
                        segment.ident
                    ),
                    "invalid path".into(),
                )
                .into());
            }
            "super" => {
                if super_allowed {
                    let ResolvedPath::Scope(scope) = &pos else {
                        bail!("unexpected pos while handling super: {pos:?}");
                    };
                    ensure!(
                        scope.is_module() || scope.is_package_root(),
                        "unexpected pos while handling super: {pos:?}"
                    );
                    let parent = scope.parent().ok_or_else(|| {
                        Error::single(
                            ErrorId::TooManySuperInPath,
                            &segment.ident,
                            "too many leading `super` keywords".into(),
                            "too many `super`".into(),
                        )
                    })?;
                    pos = ResolvedPath::Scope(parent.current_module_or_root());
                } else {
                    return Err(Error::single(
                        ErrorId::KeywordNotAtStartOfPath,
                        &segment.ident,
                        format!(
                            "`{}` in paths can only be used in start position",
                            segment.ident
                        ),
                        "invalid path".into(),
                    )
                    .into());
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
                        let new_component = ScopePathComponent::Module((&segment.ident).into());
                        let definition =
                            scope.type_namespace.get(&segment.ident).ok_or_else(|| {
                                // TODO: pretty display
                                Error::single(
                                    ErrorId::UnresolvedNameInPath,
                                    &segment.ident,
                                    format!(
                                        "cannot find `{}` in `{:?}`",
                                        segment.ident, scope_path
                                    ),
                                    "not found".into(),
                                )
                            })?;
                        match definition {
                            TypeNamespaceItem::Module(_module_definition) => {
                                pos = ResolvedPath::Scope(scope_path.join(new_component));
                            }
                            TypeNamespaceItem::Enum(enum_definition) => {
                                pos = ResolvedPath::Type {
                                    scope_path: Some(scope_path.clone()),
                                    type_: Type::Enum(enum_definition.clone()),
                                };
                            }
                            TypeNamespaceItem::Struct(struct_definition) => {
                                pos = ResolvedPath::Type {
                                    scope_path: Some(scope_path.clone()),
                                    type_: Type::Struct(struct_definition.clone()),
                                };
                            }
                            TypeNamespaceItem::Trait(trait_) => {
                                pos = ResolvedPath::Trait(trait_.clone());
                            }
                        }
                    }
                    ResolvedPath::Type { scope_path, type_ } => {
                        if let Type::Enum(enum_) = type_ {
                            if enum_.variants.contains(&segment.ident.to_string()) {
                                pos = ResolvedPath::EnumVariant {
                                    scope_path: scope_path
                                        .as_ref()
                                        .context("there are no enums in language prelude")?
                                        .clone(),
                                    type_: enum_.clone(),
                                    variant: segment.ident.to_string(),
                                };
                            } else {
                                return Err(Error::single(
                                    ErrorId::UnresolvedNameInPath,
                                    &segment.ident,
                                    format!("cannot find `{}` in `{}`", segment.ident, type_),
                                    "not found".into(),
                                )
                                .into());
                            }
                        } else {
                            return Err(Error::single(
                                ErrorId::UnresolvedNameInPath,
                                &segment.ident,
                                format!("cannot find `{}` in `{}`", segment.ident, type_),
                                "not found".into(),
                            )
                            .into());
                        }
                    }
                    ResolvedPath::EnumVariant {
                        scope_path,
                        type_,
                        variant,
                    } => {
                        // We cannot go deeper in an enum value.
                        // TODO: pretty display
                        return Err(Error::single(
                            ErrorId::UnresolvedNameInPath,
                            &segment.ident,
                            format!(
                                "cannot find `{}` in `{:?}::{}::{}`",
                                segment.ident, scope_path, type_.ident, variant
                            ),
                            "not found".into(),
                        )
                        .into());
                    }
                    ResolvedPath::Function { definition } => {
                        // We cannot go deeper in an function definition.
                        return Err(Error::single(
                            ErrorId::UnresolvedName,
                            segment,
                            format!(
                                "unresolved name {} in {:?}",
                                segment.ident, definition.scope
                            ),
                            "unresolved name".into(),
                        )
                        .into());
                    }
                    ResolvedPath::Trait(_) => {
                        return Err(unsupported(&segment.ident, "path nested in trait").into());
                    }
                }
            }
        }
    }

    Ok(pos)
}
