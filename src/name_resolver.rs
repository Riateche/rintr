use {
    crate::{
        context::InterpreterContext,
        definitions::{FunctionDefinition, enum_::EnumVariantDefinition},
        error::{Error, ErrorId, unsupported},
        scope::{ScopePath, ScopePathComponent, TypeNamespaceItem, ValueNamespaceItem},
        struct_::StructDefinition,
        trait_::TraitDefinition,
        type_::Type,
        value::{FnValue, ValueBox},
    },
    anyhow::{Context, bail, ensure},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone)]
pub enum ResolvedPath {
    Type(Type),
    Trait(TraitDefinition),
    EnumVariant(EnumVariantDefinition),
    Function(FunctionDefinition),
    UnitStruct(StructDefinition),
    UnitVariant(EnumVariantDefinition),
    Module(ScopePath),
}

impl ResolvedPath {
    #[expect(dead_code, reason = "we may use it later for extra diagnostics")]
    pub fn description_for_error(&self) -> String {
        match self {
            ResolvedPath::Module(scope_path) => format!("module `{scope_path}`"),
            ResolvedPath::Type(type_) => format!("{type_}"),
            ResolvedPath::Trait(trait_) => format!("trait `{}`", trait_.syn_item.ident),
            ResolvedPath::Function(definition) => {
                format!("function `{}`", definition.ident)
            }
            ResolvedPath::UnitStruct(definition) => {
                format!("struct `{}`", definition.ident())
            }
            ResolvedPath::UnitVariant(variant) => {
                format!(
                    "enum variant `{}::{}`",
                    variant.enum_().ident(),
                    variant.ident()
                )
            }
            ResolvedPath::EnumVariant(variant) => {
                format!(
                    "enum variant `{}::{}`",
                    variant.enum_().ident(),
                    variant.ident()
                )
            }
        }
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

fn ensure_keyword_is_first_segment(
    is_first_segment: bool,
    segment: &syn::PathSegment,
) -> anyhow::Result<()> {
    if !is_first_segment {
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
    Ok(())
}

pub fn resolve_path_as_enum_variant(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<EnumVariantDefinition> {
    let resolved_path = resolve_path(context, from_scope_path, path, LookupQuery::EnumVariant)?;
    if let ResolvedPath::EnumVariant(v) = resolved_path {
        Ok(v)
    } else {
        bail!("path as enum variant resolved to {resolved_path:?}")
    }
}

pub fn resolve_path_as_type(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<Type> {
    let resolved_path = resolve_path(context, from_scope_path, path, LookupQuery::Type)?;
    if let ResolvedPath::Type(type_) = resolved_path {
        Ok(type_)
    } else {
        bail!("path as type resolved to {resolved_path:?}")
    }
}

pub enum StructVariantOrUnion {
    Struct(StructDefinition),
    EnumVariant(EnumVariantDefinition),
    // Unions are not supported yet.
}

pub fn resolve_path_as_struct_variant_or_union(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<StructVariantOrUnion> {
    let resolved_path = resolve_path(
        context,
        from_scope_path,
        path,
        LookupQuery::StructVariantOrUnion,
    )?;
    match resolved_path {
        ResolvedPath::Type(Type::Struct(d)) => Ok(StructVariantOrUnion::Struct(d)),
        ResolvedPath::EnumVariant(v) => Ok(StructVariantOrUnion::EnumVariant(v)),
        _ => bail!("path as type or enum variant resolved to {resolved_path:?}"),
    }
}

pub fn resolve_path_as_trait(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<TraitDefinition> {
    let resolved_path = resolve_path(context, from_scope_path, path, LookupQuery::Trait)?;
    if let ResolvedPath::Trait(trait_) = resolved_path {
        Ok(trait_)
    } else {
        bail!("path as trait resolved to {resolved_path:?}")
    }
}

pub fn resolve_path_as_value(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<ValueBox> {
    let resolved_path = resolve_path(context, from_scope_path, path, LookupQuery::Value)?;
    match resolved_path {
        ResolvedPath::Module(_) => bail!("path as value resolved to module"),
        ResolvedPath::Type(_) => bail!("path as value resolved to type"),
        ResolvedPath::Trait(_) => bail!("path as value resolved to trait"),
        ResolvedPath::EnumVariant(_) => bail!("path as value resolved to enum variant"),
        ResolvedPath::Function(definition) => Ok(ValueBox::new(FnValue(definition))),
        ResolvedPath::UnitStruct(struct_definition) => Ok(ValueBox::new(
            struct_definition
                .create_unit_value()
                .context("non-unit struct in ")?,
        )),
        ResolvedPath::UnitVariant(variant_definition) => Ok(ValueBox::new(
            variant_definition
                .create_unit_value()
                .context("non-unit struct in ")?,
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LookupQuery {
    /// Looking for any items that can be imported.
    ///
    /// See [https://doc.rust-lang.org/reference/items/use-declarations.html?highlight=use#r-items.use.path].
    Importable,
    /// Looking for a module, e.g. for `pub(in ...)`.
    Module,
    /// Looking for a type, e.g. `fn x() -> ...`.
    Type,
    /// Looking for a trait, e.g. `impl ... for u32 {}`.
    Trait,
    /// Looking for a value, e.g. `let x = ...;`.
    Value,
    /// Looking for enum variant, e.g. in match pattern.
    EnumVariant,
    /// Either type or enum variant, e.g. `let x = ... { a: 1 };`
    StructVariantOrUnion,
}

impl LookupQuery {
    fn text_for_error(&self) -> &str {
        match self {
            LookupQuery::Type => "type",
            LookupQuery::Trait => "trait",
            LookupQuery::Value => "value",
            LookupQuery::Importable => "item",
            LookupQuery::Module => "module",
            LookupQuery::EnumVariant => "enum variant",
            LookupQuery::StructVariantOrUnion => "struct, variant or union",
        }
    }
}

enum ResolvedSegment {
    Scope(ScopePath),
    Output(ResolvedPath),
}

fn expected_x_got_y_error(expected: LookupQuery, found: &str, path: &syn::Path) -> anyhow::Error {
    let error_id = match expected {
        LookupQuery::Type => ErrorId::ExpectedType,
        LookupQuery::Trait => ErrorId::ExpectedTrait,
        LookupQuery::Value => ErrorId::ExpectedValue,
        LookupQuery::Importable => ErrorId::ExpectedItem,
        LookupQuery::Module => ErrorId::ExpectedModule,
        LookupQuery::EnumVariant => ErrorId::ExpectedEnumVariant,
        LookupQuery::StructVariantOrUnion => ErrorId::ExpectedStructVariantOrUnion,
    };
    let expected_text = expected.text_for_error();
    let Some(last_segment) = path.segments.last() else {
        return anyhow::format_err!("empty path");
    };
    let found_text = last_segment.ident.to_string();
    Error::single(
        error_id,
        path,
        format!("expected {expected_text}, found {found} `{found_text}`"),
        format!("not a {expected_text}"),
    )
    .into()
}

fn resolve_path(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
    lookup_query: LookupQuery,
) -> anyhow::Result<ResolvedPath> {
    let mut segments = path.segments.iter().enumerate().peekable();
    let mut pos = from_scope_path.clone();

    // Allowed path forms with `super`:
    // * `self::super::super::...`
    // * `super::super::...`
    // Following a regular path segment with `super` is not allowed.
    let mut super_allowed = true;

    while let Some((segment_index, segment)) = segments.next() {
        let is_first_segment = segment_index == 0;
        let is_last_segment = segments.peek().is_none();
        if !segment.arguments.is_none() {
            return Err(unsupported(&segment.arguments, "path arguments").into());
        }
        let resolved = match segment.ident.to_string().as_str() {
            "crate" => {
                // `crate` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(is_first_segment, segment)?;
                // `::crate` is not allowed.
                ensure_no_leading_colon(path, segment)?;
                // `super` is not allowed after `crate`.
                super_allowed = false;
                let new_pos = from_scope_path.package_root();
                if is_last_segment {
                    if lookup_query == LookupQuery::Module
                        || lookup_query == LookupQuery::Importable
                    {
                        ResolvedSegment::Output(ResolvedPath::Module(new_pos))
                    } else {
                        return Err(expected_x_got_y_error(lookup_query, "module", path));
                    }
                } else {
                    ResolvedSegment::Scope(new_pos)
                }
            }
            "self" => {
                // `self` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(is_first_segment, segment)?;
                // `::self` is not allowed.
                ensure_no_leading_colon(path, segment)?;
                // Initial scope can be (for example) inside an impl or a function,
                // but `self` refers to the current module.
                let new_pos = from_scope_path.current_module_or_root();
                if is_last_segment {
                    if lookup_query == LookupQuery::Module
                        || lookup_query == LookupQuery::Importable
                    {
                        ResolvedSegment::Output(ResolvedPath::Module(new_pos))
                    } else {
                        return Err(expected_x_got_y_error(lookup_query, "module", path));
                    }
                } else {
                    ResolvedSegment::Scope(new_pos)
                }
            }
            "Self" => {
                // `Self` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(is_first_segment, segment)?;
                // `::Self` is not allowed.
                ensure_no_leading_colon(path, segment)?;
                // `super` is not allowed after `Self`.
                #[expect(unused_assignments, reason = "unimplemented yet")]
                {
                    super_allowed = false;
                }
                return Err(unsupported(&segment.arguments, "path starting with Self").into());
            }
            "super" => {
                // `::super` is not allowed.
                ensure_no_leading_colon(path, segment)?;
                // `super` is only allowed at the start of path or following `self` or another `super`.
                if !super_allowed {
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
                let current_module = if is_first_segment {
                    // Initial scope can be (for example) inside an impl or a function,
                    // but the first `super` refers to the parent of the current module.
                    pos.current_module_or_root()
                } else {
                    // Previous segments could only be `self` or `super`, so
                    // `pos` cannot point at anything other than a module or root.
                    ensure!(
                        pos.is_module() || pos.is_package_root(),
                        "unexpected pos while handling super: {pos:?}"
                    );
                    pos
                };
                let parent = current_module.parent().ok_or_else(|| {
                    Error::single(
                        ErrorId::TooManySuperInPath,
                        &segment.ident,
                        "too many leading `super` keywords".into(),
                        "too many `super`".into(),
                    )
                })?;
                // Previous module could be nested in another non-module scope,
                // so we need to descend to the module scope again.
                let new_pos = parent.current_module_or_root();
                if is_last_segment {
                    if lookup_query == LookupQuery::Module
                        || lookup_query == LookupQuery::Importable
                    {
                        ResolvedSegment::Output(ResolvedPath::Module(new_pos))
                    } else {
                        return Err(expected_x_got_y_error(lookup_query, "module", path));
                    }
                } else {
                    ResolvedSegment::Scope(new_pos)
                }
            }
            // It's a regular path segment.
            _ => {
                // `super` is not allowed after regular segments.
                super_allowed = false;

                if is_first_segment && path.leading_colon.is_some() {
                    return Err(unsupported(&segment, "reference to another crate").into());
                }

                // If we're not on the last segment, we should always use type namespace because any
                // items that create scopes (modules, functions, types, etc) are in type namespace.
                let use_type_namespace = !is_last_segment
                    || match lookup_query {
                        LookupQuery::Importable => true,
                        LookupQuery::Module => true,
                        LookupQuery::EnumVariant => true,
                        LookupQuery::Type => true,
                        LookupQuery::Trait => true,
                        LookupQuery::Value => false,
                        LookupQuery::StructVariantOrUnion => true,
                    };

                // For the first segment, we'll walk through visible scopes to find the item.
                // For the other segments, there is an unconditional break at the end of the loop,
                // so we'll only look at the current scope.
                let mut walker = context.scopes.walker(pos.clone());
                loop {
                    let scope = walker.current()?;
                    if use_type_namespace {
                        if let Some(definition) = scope.type_namespace.get(&segment.ident) {
                            let resolved = match definition {
                                TypeNamespaceItem::Module(_module_definition) => {
                                    let new_component =
                                        ScopePathComponent::Module(segment.ident.clone());
                                    let new_pos = scope.path.join(new_component);
                                    if is_last_segment {
                                        if lookup_query == LookupQuery::Module
                                            || lookup_query == LookupQuery::Importable
                                        {
                                            ResolvedSegment::Output(ResolvedPath::Module(new_pos))
                                        } else {
                                            return Err(expected_x_got_y_error(
                                                lookup_query,
                                                "module",
                                                path,
                                            ));
                                        }
                                    } else {
                                        ResolvedSegment::Scope(new_pos)
                                    }
                                }
                                TypeNamespaceItem::Enum(enum_definition) => {
                                    if is_last_segment {
                                        if lookup_query == LookupQuery::Type
                                            || lookup_query == LookupQuery::Importable
                                        {
                                            ResolvedSegment::Output(ResolvedPath::Type(Type::Enum(
                                                enum_definition.clone(),
                                            )))
                                        } else {
                                            return Err(expected_x_got_y_error(
                                                lookup_query,
                                                "enum",
                                                path,
                                            ));
                                        }
                                    } else {
                                        let new_component =
                                            ScopePathComponent::Type(segment.ident.clone());
                                        let new_pos = scope.path.join(new_component);
                                        ResolvedSegment::Scope(new_pos)
                                    }
                                }
                                TypeNamespaceItem::EnumVariant(variant) => {
                                    if let Some((_, next)) = segments.peek() {
                                        return Err(Error::single(
                                            ErrorId::UnresolvedNameInPath,
                                            &segment.ident,
                                            format!(
                                                "cannot find `{}` in enum variant `{}`",
                                                next.ident, scope.path
                                            ),
                                            "not found".into(),
                                        )
                                        .into());
                                    } else {
                                        // It's the last segment.
                                        if lookup_query == LookupQuery::EnumVariant
                                            || lookup_query == LookupQuery::StructVariantOrUnion
                                            || lookup_query == LookupQuery::Importable
                                        {
                                            ResolvedSegment::Output(ResolvedPath::EnumVariant(
                                                variant.clone(),
                                            ))
                                        } else {
                                            return Err(expected_x_got_y_error(
                                                lookup_query,
                                                "enum variant",
                                                path,
                                            ));
                                        }
                                    }
                                }
                                TypeNamespaceItem::Struct(struct_definition) => {
                                    if is_last_segment {
                                        if lookup_query == LookupQuery::Type
                                            || lookup_query == LookupQuery::StructVariantOrUnion
                                            || lookup_query == LookupQuery::Importable
                                        {
                                            ResolvedSegment::Output(ResolvedPath::Type(
                                                Type::Struct(struct_definition.clone()),
                                            ))
                                        } else {
                                            return Err(expected_x_got_y_error(
                                                lookup_query,
                                                "struct",
                                                path,
                                            ));
                                        }
                                    } else {
                                        let new_component =
                                            ScopePathComponent::Type(segment.ident.clone());
                                        let new_pos = scope.path.join(new_component);
                                        ResolvedSegment::Scope(new_pos)
                                    }
                                }
                                TypeNamespaceItem::Trait(trait_) => {
                                    if is_last_segment {
                                        if lookup_query == LookupQuery::Trait
                                            || lookup_query == LookupQuery::Importable
                                        {
                                            ResolvedSegment::Output(ResolvedPath::Trait(
                                                trait_.clone(),
                                            ))
                                        } else {
                                            return Err(expected_x_got_y_error(
                                                lookup_query,
                                                "trait",
                                                path,
                                            ));
                                        }
                                    } else {
                                        let new_component =
                                            ScopePathComponent::Type(segment.ident.clone());
                                        let new_pos = scope.path.join(new_component);
                                        ResolvedSegment::Scope(new_pos)
                                    }
                                }
                            };
                            break resolved;
                        } else if is_first_segment {
                            // No matching item in scope. Check against prelude items:
                            let builtin_type = match segment.ident.to_string().as_str() {
                                "bool" => Some(Type::Bool),
                                "char" => Some(Type::Char),
                                "i8" => Some(Type::I8),
                                "i16" => Some(Type::I16),
                                "i32" => Some(Type::I32),
                                "i64" => Some(Type::I64),
                                "i128" => Some(Type::I128),
                                "isize" => Some(Type::ISize),
                                "u8" => Some(Type::U8),
                                "u16" => Some(Type::U16),
                                "u32" => Some(Type::U32),
                                "u64" => Some(Type::U64),
                                "u128" => Some(Type::U128),
                                "usize" => Some(Type::USize),
                                "f32" => Some(Type::F32),
                                "f64" => Some(Type::F64),
                                _ => None,
                            };
                            if let Some(builtin_type) = builtin_type {
                                if is_last_segment {
                                    if lookup_query == LookupQuery::Type
                                        || lookup_query == LookupQuery::Importable
                                    {
                                        break ResolvedSegment::Output(ResolvedPath::Type(
                                            builtin_type,
                                        ));
                                    } else {
                                        return Err(expected_x_got_y_error(
                                            lookup_query,
                                            "built-in type",
                                            path,
                                        ));
                                    }
                                } else {
                                    // TODO: support things like `u32::MAX`.
                                    return Err(unsupported(
                                        path,
                                        "path nested into primitive type",
                                    )
                                    .into());
                                }
                            }
                        }
                    } else {
                        // Use value namespace.
                        if let Some(definition) = scope.value_namespace.get(&segment.ident) {
                            let resolved = match definition {
                                ValueNamespaceItem::Function(definition) => {
                                    let definition = (**definition).clone();

                                    if is_last_segment {
                                        if lookup_query == LookupQuery::Value
                                            || lookup_query == LookupQuery::Importable
                                        {
                                            ResolvedSegment::Output(ResolvedPath::Function(
                                                definition,
                                            ))
                                        } else {
                                            return Err(expected_x_got_y_error(
                                                lookup_query,
                                                "function",
                                                path,
                                            ));
                                        }
                                    } else {
                                        unreachable!(
                                            "value namespace is used only for the last segment"
                                        )
                                    }
                                }
                                ValueNamespaceItem::UnitStruct(definition) => {
                                    if is_last_segment {
                                        if lookup_query == LookupQuery::Value
                                            || lookup_query == LookupQuery::Importable
                                        {
                                            ResolvedSegment::Output(ResolvedPath::UnitStruct(
                                                definition.clone(),
                                            ))
                                        } else {
                                            return Err(expected_x_got_y_error(
                                                lookup_query,
                                                "struct constructor",
                                                path,
                                            ));
                                        }
                                    } else {
                                        unreachable!(
                                            "value namespace is used only for the last segment"
                                        )
                                    }
                                }
                                ValueNamespaceItem::UnitVariant(definition) => {
                                    if is_last_segment {
                                        if lookup_query == LookupQuery::Value
                                            || lookup_query == LookupQuery::Importable
                                        {
                                            ResolvedSegment::Output(ResolvedPath::UnitVariant(
                                                definition.clone(),
                                            ))
                                        } else {
                                            return Err(expected_x_got_y_error(
                                                lookup_query,
                                                "enum variant",
                                                path,
                                            ));
                                        }
                                    } else {
                                        unreachable!(
                                            "value namespace is used only for the last segment"
                                        )
                                    }
                                }
                            };
                            break resolved;
                        }
                    };

                    let scope_path = scope.path.clone();

                    // * For non-first segment, we're only looking at the items within the current scope.
                    // * Items brought in scope outside of current module are not visible inside the module.
                    let stop = !is_first_segment
                        || walker.current_path().is_module()
                        || !walker.go_to_parent();

                    if stop {
                        return Err(
                            // TODO: pretty display
                            Error::single(
                                ErrorId::UnresolvedNameInPath,
                                &segment.ident,
                                if is_first_segment {
                                    format!("cannot find `{}` in current scope", segment.ident)
                                } else {
                                    format!("cannot find `{}` in `{}`", segment.ident, scope_path)
                                },
                                "not found".into(),
                            )
                            .into(),
                        );
                    }
                }
            }
        };

        match resolved {
            ResolvedSegment::Scope(scope_path) => {
                assert!(!is_last_segment);
                pos = scope_path;
            }
            ResolvedSegment::Output(resolved_path) => {
                assert!(is_last_segment);
                return Ok(resolved_path);
            }
        }
    }
    unreachable!("last iteration should return ResolvedSegment::Output")
}
