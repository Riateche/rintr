use {
    crate::{
        context::InterpreterContext,
        definitions::{EnumDefinition, FunctionDefinition},
        error::{Error, ErrorId, unsupported},
        scope::{
            NamespaceKind, ScopePath, ScopePathComponent, TypeNamespaceItem, ValueNamespaceItem,
        },
        struct_::StructDefinition,
        trait_::TraitDefinition,
        type_::Type,
        value::{EnumValue, FnValue, ValueBox},
    },
    anyhow::{Context, bail, ensure},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub struct EnumVariant {
    pub type_: EnumDefinition,
    pub variant: String,
}

#[derive(Debug, Clone)]
pub enum ResolvedPath {
    Scope(ScopePath),
    Type(Type),
    Trait(TraitDefinition),
    EnumVariant(EnumVariant),
    Function(FunctionDefinition),
    UnitStruct(StructDefinition),
}

impl ResolvedPath {
    #[expect(dead_code, reason = "we may use it later for extra diagnostics")]
    pub fn description_for_error(&self) -> String {
        match self {
            ResolvedPath::Scope(scope_path) => format!("module `{scope_path}`"),
            ResolvedPath::Type(type_) => format!("{type_}"),
            ResolvedPath::Trait(trait_) => format!("trait `{}`", trait_.syn_item.ident),
            ResolvedPath::EnumVariant(variant) => format!(
                "enum variant `{}::{}::{}`",
                variant.type_.parent_scope_path, variant.type_.ident, variant.variant
            ),
            ResolvedPath::Function(definition) => {
                format!("function `{}`", definition.ident)
            }
            ResolvedPath::UnitStruct(definition) => {
                format!("struct `{}`", definition.ident())
            }
        }
    }
}

pub enum ResolvedPathAsType {
    Type(Type),
    EnumVariant(EnumVariant),
    Trait(TraitDefinition),
}

impl ResolvedPathAsType {
    pub fn description_for_error(&self) -> String {
        match self {
            ResolvedPathAsType::Type(type_) => format!("{type_}"),
            ResolvedPathAsType::EnumVariant(variant) => format!(
                "enum variant `{}::{}::{}`",
                variant.type_.parent_scope_path, variant.type_.ident, variant.variant
            ),
            ResolvedPathAsType::Trait(trait_) => format!("trait `{}`", trait_.syn_item.ident),
        }
    }
}

// pub enum ResolvedPathAsValue {}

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

fn ensure_not_last(is_last_segment: bool, first_segment: &syn::PathSegment) -> anyhow::Result<()> {
    if is_last_segment {
        return Err(Error::single(
            ErrorId::UnresolvedName,
            &first_segment,
            format!("`{}` is not a valid path", first_segment.ident),
            "invalid path".into(),
        )
        .into());
    }
    Ok(())
}

pub fn resolve_path_as_type(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<ResolvedPathAsType> {
    let resolved_path = resolve_path(context, from_scope_path, path, NamespaceKind::Type)?;
    match resolved_path {
        ResolvedPath::Scope(_) => bail!("path as type resolved to scope"),
        ResolvedPath::Type(type_) => Ok(ResolvedPathAsType::Type(type_)),
        ResolvedPath::Trait(trait_) => Ok(ResolvedPathAsType::Trait(trait_)),
        ResolvedPath::EnumVariant(variant) => Ok(ResolvedPathAsType::EnumVariant(variant)),
        ResolvedPath::Function(_) => bail!("path as type resolved to function"),
        ResolvedPath::UnitStruct(_) => bail!("path as type resolved to unit struct"),
    }
}

pub fn resolve_path_as_value(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<ValueBox> {
    let resolved_path = resolve_path(context, from_scope_path, path, NamespaceKind::Value)?;
    match resolved_path {
        ResolvedPath::Scope(_) => bail!("path as value resolved to scope"),
        ResolvedPath::Type(_) => bail!("path as value resolved to type"),
        ResolvedPath::Trait(_) => bail!("path as value resolved to trait"),
        ResolvedPath::EnumVariant(variant) => Ok(ValueBox::new(EnumValue {
            type_: variant.type_,
            variant: variant.variant,
        })),
        ResolvedPath::Function(definition) => Ok(ValueBox::new(FnValue(definition))),
        ResolvedPath::UnitStruct(struct_definition) => Ok(ValueBox::new(
            struct_definition
                .create_unit_value()
                .context("non-unit struct in ")?,
        )),
    }
}

fn resolve_path(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
    namespace_kind: NamespaceKind,
) -> anyhow::Result<ResolvedPath> {
    let mut segments = path.segments.iter().peekable();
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
    let is_last_segment = path.segments.len() == 1;
    let mut pos = match first_segment.ident.to_string().as_str() {
        "crate" => {
            ensure_no_leading_colon(path, first_segment)?;
            ensure_not_last(is_last_segment, first_segment)?;
            super_allowed = false;
            ResolvedPath::Scope(from_scope_path.package_root())
        }
        "self" => {
            ensure_no_leading_colon(path, first_segment)?;
            ensure_not_last(is_last_segment, first_segment)?;
            super_allowed = true;
            ResolvedPath::Scope(from_scope_path.current_module_or_root())
        }
        "Self" => {
            ensure_no_leading_colon(path, first_segment)?;
            ensure_not_last(is_last_segment, first_segment)?;
            #[expect(unused_assignments, reason = "unimplemented yet")]
            {
                super_allowed = false;
            }
            return Err(unsupported(&first_segment.arguments, "path starting with Self").into());
        }
        "super" => {
            ensure_no_leading_colon(path, first_segment)?;
            ensure_not_last(is_last_segment, first_segment)?;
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
                                if !is_last_segment {
                                    break Some(ResolvedPath::Scope(
                                        walker.current_path().join(new_component),
                                    ));
                                }
                            }
                            TypeNamespaceItem::Enum(enum_definition) => {
                                if !is_last_segment || namespace_kind == NamespaceKind::Type {
                                    break Some(ResolvedPath::Type(Type::Enum(
                                        enum_definition.clone(),
                                    )));
                                }
                            }
                            TypeNamespaceItem::Struct(struct_definition) => {
                                if !is_last_segment || namespace_kind == NamespaceKind::Type {
                                    break Some(ResolvedPath::Type(Type::Struct(
                                        struct_definition.clone(),
                                    )));
                                }
                            }
                            TypeNamespaceItem::Trait(trait_declaration) => {
                                if !is_last_segment || namespace_kind == NamespaceKind::Type {
                                    break Some(ResolvedPath::Trait(trait_declaration.clone()));
                                }
                            }
                        }
                    }

                    if is_last_segment && namespace_kind == NamespaceKind::Value {
                        if let Some(definition) = scope.value_namespace.get(&first_segment.ident) {
                            match definition {
                                ValueNamespaceItem::Function(definition) => {
                                    let definition = (**definition).clone();
                                    break Some(ResolvedPath::Function(definition));
                                }
                                ValueNamespaceItem::UnitStruct(definition) => {
                                    break Some(ResolvedPath::UnitStruct(definition.clone()));
                                }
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
                } else if !is_last_segment || namespace_kind == NamespaceKind::Type {
                    // No matching item in scope. Check against prelude items:
                    match first_segment.ident.to_string().as_str() {
                        "bool" => ResolvedPath::Type(Type::Bool),
                        "char" => ResolvedPath::Type(Type::Char),
                        "i8" => ResolvedPath::Type(Type::I8),
                        "i16" => ResolvedPath::Type(Type::I16),
                        "i32" => ResolvedPath::Type(Type::I32),
                        "i64" => ResolvedPath::Type(Type::I64),
                        "i128" => ResolvedPath::Type(Type::I128),
                        "isize" => ResolvedPath::Type(Type::ISize),
                        "u8" => ResolvedPath::Type(Type::U8),
                        "u16" => ResolvedPath::Type(Type::U16),
                        "u32" => ResolvedPath::Type(Type::U32),
                        "u64" => ResolvedPath::Type(Type::U64),
                        "u128" => ResolvedPath::Type(Type::U128),
                        "usize" => ResolvedPath::Type(Type::USize),
                        "f32" => ResolvedPath::Type(Type::F32),
                        "f64" => ResolvedPath::Type(Type::F64),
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
                } else {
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
    };

    // All segments except the first one.
    while let Some(segment) = segments.next() {
        let is_last_segment = segments.peek().is_none();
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
                if super_allowed && !is_last_segment {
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
                let new_pos = match &pos {
                    ResolvedPath::Scope(scope_path) => {
                        let scope = context.scopes.get(scope_path)?;
                        if !is_last_segment {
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
                                    ResolvedPath::Scope(scope_path.join(new_component))
                                }
                                TypeNamespaceItem::Enum(enum_definition) => {
                                    ResolvedPath::Type(Type::Enum(enum_definition.clone()))
                                }
                                TypeNamespaceItem::Struct(struct_definition) => {
                                    ResolvedPath::Type(Type::Struct(struct_definition.clone()))
                                }
                                TypeNamespaceItem::Trait(trait_) => {
                                    ResolvedPath::Trait(trait_.clone())
                                }
                            }
                        } else {
                            return Err(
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
                                .into(),
                            );
                        }
                    }
                    ResolvedPath::Type(type_) => {
                        if let Type::Enum(enum_) = type_ {
                            // TODO: namespace handling
                            if namespace_kind == NamespaceKind::Value {
                                if enum_.variants.contains(&segment.ident.to_string()) {
                                    ResolvedPath::EnumVariant(EnumVariant {
                                        type_: enum_.clone(),
                                        variant: segment.ident.to_string(),
                                    })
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
                    ResolvedPath::EnumVariant(variant) => {
                        // We cannot go deeper in an enum value.
                        // TODO: pretty display
                        return Err(Error::single(
                            ErrorId::UnresolvedNameInPath,
                            &segment.ident,
                            format!(
                                "cannot find `{}` in `{}::{}::{}`",
                                segment.ident,
                                variant.type_.parent_scope_path,
                                variant.type_,
                                variant.variant,
                            ),
                            "not found".into(),
                        )
                        .into());
                    }
                    ResolvedPath::Function(definition) => {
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
                    ResolvedPath::UnitStruct(_) => {
                        bail!("unexpected nesting into UnitStruct");
                    }
                };
                pos = new_pos;
            }
        }
    }

    Ok(pos)
}
