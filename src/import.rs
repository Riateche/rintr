use {
    crate::{
        bail,
        context::InterpreterContext,
        ensure,
        error::{Context, Error, ErrorId, ErrorLevel, Result},
        namespace::{
            MacroNamespaceItem, NamespaceKind, TypeNamespaceItem, TypeNamespaceItemKind,
            ValueNamespaceItem, Visibility,
        },
        package_id::PackageId,
        path_resolver::{PathContext, ResolvedImportPath, ResolvedPath, resolve_path},
        scope_path::ScopePath,
        type_::Type,
    },
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::fmt::Display,
    syn::{Ident, spanned::Spanned},
};

#[derive(Debug)]
pub struct NaiveImport {
    path: ImportTargetPath,
    visibility: Visibility,
    /// Identificator, under which the import is visible in the current scope.
    /// It may be different from the last component of the target path if the
    /// `use <path> as <ident>` construction is used.
    /// `None` for underscore and glob imports.
    import_as: Option<Ident>,
    only_type_namespace: bool,
}

impl NaiveImport {
    pub fn new(
        path: ImportTargetPath,
        visibility: Visibility,
        import_as: Option<Ident>,
        only_type_namespace: bool,
        span: Span,
    ) -> Result<Self> {
        let import_as = if let Some(import_as) = import_as {
            ensure!(
                !path.is_glob(),
                ErrorLevel::Detailed,
                "glob import cannot be renamed"
            );
            if import_as == "_" {
                None
            } else {
                Some(import_as)
            }
        } else if path.is_glob() {
            None
        } else {
            Some(
                path.segments
                    .last()
                    .ok_or_else(|| {
                        Error::new(
                            ErrorId::UnnamedImport,
                            &span,
                            "imports need to be explicitly named",
                            "unnamed import",
                            ErrorLevel::Detailed,
                        )
                    })?
                    .clone(),
            )
        };

        if import_as.as_ref().is_some_and(|i| i == "self") {
            bail!(Error::new(
                ErrorId::UnnamedImport,
                &import_as,
                "imports need to be explicitly named",
                "unnamed import",
                ErrorLevel::Detailed,
            ));
        }

        if path.starts_with_colon && path.segments.is_empty() {
            if path.is_glob() {
                bail!(Error::new(
                    ErrorId::ExternPreludeGlobImport,
                    &span,
                    "cannot glob-import all possible crates",
                    "glob import from extern prelude",
                    ErrorLevel::Detailed,
                ));
            } else {
                bail!(Error::new(
                    ErrorId::ExternPreludeImport,
                    &span,
                    "extern prelude cannot be imported",
                    "extern prelude import",
                    ErrorLevel::Detailed,
                ));
            }
        }

        Ok(Self {
            path,
            visibility,
            import_as,
            only_type_namespace,
        })
    }

    pub fn import_as(&self) -> Option<&Ident> {
        self.import_as.as_ref()
    }

    pub fn visibility(&self) -> &Visibility {
        &self.visibility
    }

    pub fn path(&self) -> &ImportTargetPath {
        &self.path
    }

    pub fn only_type_namespace(&self) -> bool {
        self.only_type_namespace
    }
}

fn flatten_single_import(
    ident: &Ident,
    import_as: Option<&Ident>,
    span: &Span,
    in_group: bool,
    visibility: &Visibility,
    prefix: &ImportTargetPath,
) -> Result<Vec<NaiveImport>> {
    let mut path = prefix.clone();
    if ident == "self" && in_group {
        // `...::{self}` imports only use Type namespace.
        Ok(vec![NaiveImport::new(
            path,
            visibility.clone(),
            import_as.cloned(),
            true,
            span.clone(),
        )?])
    } else {
        // Regular imports use all namespaces.
        path.segments.push(ident.clone());
        Ok(vec![NaiveImport::new(
            path,
            visibility.clone(),
            import_as.cloned(),
            false,
            span.clone(),
        )?])
    }
}

pub fn flatten_imports(
    use_tree: &syn::UseTree,
    in_group: bool,
    visibility: &Visibility,
    prefix: &ImportTargetPath,
) -> Result<Vec<NaiveImport>> {
    match use_tree {
        syn::UseTree::Path(path) => {
            let mut prefix = prefix.clone();
            prefix.segments.push(path.ident.clone());
            flatten_imports(&path.tree, false, visibility, &prefix)
        }
        syn::UseTree::Name(name) => flatten_single_import(
            &name.ident,
            None,
            &use_tree.span(),
            in_group,
            visibility,
            prefix,
        ),
        syn::UseTree::Rename(rename) => flatten_single_import(
            &rename.ident,
            Some(&rename.rename),
            &use_tree.span(),
            in_group,
            visibility,
            prefix,
        ),
        syn::UseTree::Glob(glob) => {
            let mut path = prefix.clone();
            path.glob = Some(glob.clone());
            // For glob imports, the parent path must be resolved in Type namespace.
            Ok(vec![NaiveImport::new(
                path,
                visibility.clone(),
                None,
                true,
                use_tree.span().into_owned(),
            )?])
        }
        syn::UseTree::Group(group) => {
            let mut paths = Vec::new();
            for item in &group.items {
                let sub_paths = flatten_imports(item, true, visibility, prefix)?;
                paths.extend(sub_paths);
            }
            Ok(paths)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum ResolveState {
    Unknown,
    Resolved(ResolvedImportPath),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportTargetPath {
    /// Import starts with `::`
    pub starts_with_colon: bool,
    /// Path segments (always non-empty)
    pub segments: Vec<Ident>,
    /// Last part of a glob import ("*")
    pub glob: Option<syn::UseGlob>,
}

impl Display for ImportTargetPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.starts_with_colon {
            write!(f, "::")?;
        }
        write!(f, "{}", self.segments.iter().join("::"))?;
        if self.is_glob() {
            write!(f, "::*")?;
        }
        Ok(())
    }
}

impl ImportTargetPath {
    pub fn is_glob(&self) -> bool {
        self.glob.is_some()
    }

    pub fn to_syn_path(&self) -> syn::Path {
        syn::Path {
            leading_colon: self.starts_with_colon.then_some(Default::default()),
            segments: self
                .segments
                .iter()
                .map(|ident| syn::PathSegment {
                    arguments: syn::PathArguments::None,
                    ident: ident.clone(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Import {
    /// Path of the items to import.
    pub target: ImportTargetPath,
    /// Visibility of the import itself.
    pub visibility: Visibility,
    /// Identificator, under which the import is visible in the current scope.
    /// It may be different from the last component of the target path if the
    /// `use <path> as <ident>` construction is used.
    /// `None` for underscore and glob imports.
    pub ident: Option<Ident>,
    /// State of the name resolution across all the namespaces.
    pub resolve_state: IndexMap<NamespaceKind, ResolveState>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Imports {
    pub imports: Vec<Import>,
}

impl Imports {
    pub fn new() -> Self {
        Imports {
            imports: Vec::new(),
        }
    }
}

#[derive(Debug)]
struct ImportResolveResult {
    import_index: usize,
    namespace: NamespaceKind,
    resolved_path: ResolvedImportPath,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedGlobImport {
    pub span: Span,
    pub base_scope: ScopePath,
}

fn resolve_imports_once_in_scope(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    return_resolve_errors: bool,
    errors: &mut Vec<Error>,
) -> Result<Vec<(ScopePath, Vec<ImportResolveResult>)>> {
    let scope = context.scopes.get(scope_path)?;
    let mut resolved_in_scope = Vec::new();
    for (import_index, import) in scope.imports.imports.iter().enumerate() {
        let mut any_resolved = false;
        for (namespace, state) in &import.resolve_state {
            match state {
                ResolveState::Unknown => {
                    let new_state =
                        resolve_import(context, &scope.path, &import.target, *namespace, false)?;
                    match new_state {
                        ResolveState::Unknown => {}
                        ResolveState::Resolved(resolved_path) => {
                            resolved_in_scope.push(ImportResolveResult {
                                import_index,
                                namespace: *namespace,
                                resolved_path,
                            });
                        }
                    }
                }
                ResolveState::Resolved(_) => {
                    any_resolved = true;
                }
            }
        }
        if return_resolve_errors && !any_resolved {
            match resolve_import(
                context,
                &scope.path,
                &import.target,
                NamespaceKind::Type,
                true,
            ) {
                Ok(_) => bail!(
                    ErrorLevel::Detailed,
                    "expected resolve_import to fail because it failed before"
                ),
                Err(err) => errors.push(err),
            }
        }
    }
    let mut resolved = Vec::new();
    if !resolved_in_scope.is_empty() {
        resolved.push((scope.path.clone(), resolved_in_scope));
    }

    let child_scope_paths: Vec<_> = scope
        .child_scopes
        .values()
        .map(|scope| scope.path.clone())
        .collect();
    for scope_path in child_scope_paths {
        let imports =
            resolve_imports_once_in_scope(context, &scope_path, return_resolve_errors, errors)?;
        resolved.extend(imports);
    }
    Ok(resolved)
}

/// Fold every import failure into one error, so the caller sees all of them at once.
fn combine_import_errors(mut errors: Vec<Error>) -> Error {
    // A lone failure is its own best headline; only a group needs a summary above it.
    if errors.len() == 1 {
        return errors.remove(0);
    }
    let mut combined = Error::new_spanless(
        ErrorId::UnresolvedImport,
        format!(
            "{} issues encountered during import resolution",
            errors.len()
        ),
        ErrorLevel::Detailed,
    );
    for error in &errors {
        combined.add_details(error.details());
    }
    combined
}

pub fn resolve_imports(context: &mut InterpreterContext, package_id: &PackageId) -> Result<()> {
    let root_scope = ScopePath::new_package_root(package_id.clone());
    let mut errors = Vec::new();
    loop {
        let resolved = resolve_imports_once_in_scope(context, &root_scope, false, &mut errors)?;
        if resolved.is_empty() {
            break;
        }
        for (scope_path, resolved_imports) in resolved {
            let scope = context.scopes.get_mut(&scope_path)?;
            for resolved_import in resolved_imports {
                let import = &mut scope.imports.imports[resolved_import.import_index];
                if let Some(glob) = import.target.glob.clone() {
                    let ResolvedImportPath::TypeNamespaceItem(kind) =
                        &resolved_import.resolved_path
                    else {
                        bail!(
                            ErrorLevel::Detailed,
                            "expected Type namespace resolution for glob import"
                        );
                    };

                    let base_scope = match kind {
                        TypeNamespaceItemKind::ExternCrate(package_id) => {
                            ScopePath::new_package_root(package_id.clone())
                        }
                        TypeNamespaceItemKind::Module(scope_path) => scope_path.clone(),
                        TypeNamespaceItemKind::Enum(item) => item.enum_scope_path().clone(),
                        TypeNamespaceItemKind::Struct(_)
                        | TypeNamespaceItemKind::Union(_)
                        | TypeNamespaceItemKind::Trait(_)
                        | TypeNamespaceItemKind::TraitAlias(_)
                        | TypeNamespaceItemKind::TypeAlias(_)
                        | TypeNamespaceItemKind::EnumVariant(_)
                        | TypeNamespaceItemKind::PrimitiveType(_) => {
                            bail!(Error::new(
                                ErrorId::InvalidGlobImportBase,
                                &import
                                    .target
                                    .segments
                                    .last()
                                    .context(ErrorLevel::Detailed, "empty path")?,
                                format!("cannot glob-import from {}", kind.description_for_error()),
                                "expected module or enum",
                                ErrorLevel::Detailed,
                            ));
                        }
                    };
                    scope.glob_imports.push(ResolvedGlobImport {
                        span: glob.span().into_owned(),
                        base_scope,
                    });
                } else if let Some(ident) = import.ident.clone() {
                    match resolved_import.resolved_path.clone() {
                        ResolvedImportPath::TypeNamespaceItem(item) => {
                            ensure!(
                                resolved_import.namespace == NamespaceKind::Type,
                                ErrorLevel::Detailed,
                                format!(
                                    "namespace kind mismatch: {:?}, {:?}",
                                    resolved_import, import
                                )
                            );
                            tracing::trace!(
                                "resolved Type import {}\n  -> {:?}\n",
                                import.target,
                                item
                            );
                            scope.type_namespace.add(
                                &ident,
                                TypeNamespaceItem {
                                    visibility: import.visibility.clone(),
                                    kind: item,
                                },
                            )?;
                            tracing::trace!("imported type item {} to scope {}", ident, scope_path);
                        }
                        ResolvedImportPath::ValueNamespaceItem(kind) => {
                            ensure!(
                                resolved_import.namespace == NamespaceKind::Value,
                                ErrorLevel::Detailed,
                                "namespace kind mismatch"
                            );
                            tracing::trace!("resolved Value import {:?}\n  -> {:?}", import, kind);
                            scope.value_namespace.add(
                                &ident,
                                ValueNamespaceItem {
                                    visibility: import.visibility.clone(),
                                    kind,
                                },
                            )?;
                        }
                        ResolvedImportPath::MacroNamespaceItem(item) => {
                            ensure!(
                                resolved_import.namespace == NamespaceKind::Macro,
                                ErrorLevel::Detailed,
                                "namespace kind mismatch"
                            );
                            tracing::trace!("resolved Macro import {:?}\n  -> {:?}", import, item);
                            if scope.macro_namespace.get(&ident).is_some_and(|old| {
                                old.is_macro_rules_item && old.parent_scope == item.parent_scope
                            }) {
                                // Allow shadowing the macro with re-export of itself.
                                scope.macro_namespace.remove(&ident)?;
                            }
                            scope.macro_namespace.add(
                                &ident,
                                MacroNamespaceItem {
                                    visibility: import.visibility.clone(),
                                    is_macro_rules_item: false,
                                    parent_scope: item.parent_scope,
                                    ident: item.ident,
                                },
                            )?;
                        }
                    }
                } else {
                    // Underscore import.

                    // TODO: support other namespaces
                    if let ResolvedImportPath::TypeNamespaceItem(item) =
                        resolved_import.resolved_path.clone()
                    {
                        ensure!(
                            resolved_import.namespace == NamespaceKind::Type,
                            ErrorLevel::Detailed,
                            format!(
                                "namespace kind mismatch: {:?}, {:?}",
                                resolved_import, import
                            )
                        );
                        tracing::trace!(
                            "resolved Type import {}\n  -> {:?}\n",
                            import.target,
                            item
                        );
                        let item_description = item.description_for_error();
                        scope.type_namespace.add_anonymous(TypeNamespaceItem {
                            visibility: import.visibility.clone(),
                            kind: item,
                        });
                        tracing::trace!(
                            "imported type item {} (anonymous) to scope {}",
                            item_description,
                            scope_path
                        );
                    }
                }
                import.resolve_state.insert(
                    resolved_import.namespace,
                    ResolveState::Resolved(resolved_import.resolved_path),
                );
            }
        }
    }
    resolve_imports_once_in_scope(context, &root_scope, true, &mut errors)?;
    if !errors.is_empty() {
        return Err(combine_import_errors(errors));
    }
    Ok(())
}

fn resolve_import(
    context: &InterpreterContext,
    import_scope_path: &ScopePath,
    target: &ImportTargetPath,
    namespace: NamespaceKind,
    return_resolve_errors: bool,
) -> Result<ResolveState> {
    match resolve_path(
        context,
        None,
        import_scope_path,
        None,
        &target.to_syn_path(),
        namespace,
        PathContext::Import,
        // Import resolution iterates to a fixpoint. Every attempt but the last discards its
        // error (see the `Err` arm below), so only the final reporting pass needs details.
        if return_resolve_errors {
            ErrorLevel::Detailed
        } else {
            ErrorLevel::Minimal
        },
    ) {
        Ok(output) => {
            if target.is_glob() {
                let is_same = match &output {
                    ResolvedPath::TypeNamespaceItem(TypeNamespaceItemKind::Module(scope_path)) => {
                        import_scope_path == scope_path
                    }
                    ResolvedPath::TypeNamespaceItem(TypeNamespaceItemKind::ExternCrate(
                        package_id,
                    )) => import_scope_path == &ScopePath::new_package_root(package_id.clone()),
                    _ => false,
                };

                if is_same {
                    bail!(Error::new(
                        ErrorId::InvalidGlobImportBase,
                        target
                            .segments
                            .last()
                            .context(ErrorLevel::Detailed, "empty path")?,
                        "cannot glob-import a module into itself",
                        "cannot glob-import a module into itself",
                        ErrorLevel::Detailed,
                    ));
                }
            }
            tracing::trace!(
                "resolved import\nscope: {import_scope_path}\ntarget: {target}\nnamespace: {namespace:?}\noutput: {output:?}\n"
            );
            let converted = match output {
                ResolvedPath::TypeNamespaceItem(item) => {
                    ResolvedImportPath::TypeNamespaceItem(item)
                }
                ResolvedPath::ValueNamespaceItem(item) => {
                    ResolvedImportPath::ValueNamespaceItem(item)
                }
                ResolvedPath::SelfValue(_) => {
                    bail!(ErrorLevel::Detailed, "`Self` cannot be used in imports");
                }
                ResolvedPath::ImplItem(_) => {
                    bail!(ErrorLevel::Detailed, "impl items cannot be used in imports")
                }
                ResolvedPath::MacroNamespaceItem(item) => {
                    ResolvedImportPath::MacroNamespaceItem(item)
                }
                ResolvedPath::Type(type_) => match type_ {
                    Type::Numeric(_) | Type::Str | Type::Never => {
                        ResolvedImportPath::TypeNamespaceItem(TypeNamespaceItemKind::PrimitiveType(
                            type_,
                        ))
                    }
                    Type::Slice { .. }
                    | Type::Tuple(_)
                    | Type::Enum(..)
                    | Type::Struct(..)
                    | Type::Fn(..)
                    | Type::Ref { .. }
                    | Type::RefMut { .. }
                    | Type::DeferredDeref { .. }
                    | Type::GenericParameter(..)
                    | Type::AssociatedType(_)
                    | Type::Unknown(_)
                    | Type::Infer => {
                        bail!(
                            ErrorLevel::Detailed,
                            format!("unexpected resolution of type in import: {type_:?}")
                        )
                    }
                },
                ResolvedPath::Trait(_) => bail!(
                    ErrorLevel::Detailed,
                    "unexpected resolution of trait in import"
                ),
                ResolvedPath::EnumVariant(_) => {
                    bail!(
                        ErrorLevel::Detailed,
                        "unexpected resolution of enum variant in import"
                    )
                }
                ResolvedPath::EnumVariantValue(_) => {
                    bail!(
                        ErrorLevel::Detailed,
                        "unexpected resolution of enum variant value in import"
                    )
                }
                ResolvedPath::Function(_) => {
                    bail!(
                        ErrorLevel::Detailed,
                        "unexpected resolution of function in import"
                    )
                }
            };
            Ok(ResolveState::Resolved(converted))
        }
        Err(e) => {
            if return_resolve_errors {
                Err(e)
            } else {
                Ok(ResolveState::Unknown)
            }
        }
    }
}
