use {
    crate::{
        Error, ErrorId,
        context::InterpreterContext,
        error::Errors,
        name_resolver::{ResolvedPath, resolve_path},
        namespace::{
            MacroNamespaceStage1Item, NamespaceKind, TypeNamespaceStage1Item,
            ValueNamespaceStage1Item, Visibility,
        },
        package_id::PackageId,
        scope_path::ScopePath,
    },
    anyhow::{bail, ensure},
    itertools::Itertools,
    proc_macro2::Span,
    std::{collections::BTreeMap, fmt::Display},
    syn::{Ident, spanned::Spanned},
};

#[derive(Debug)]
pub struct NaiveImport {
    path: ImportTargetPath,
    visibility: Visibility,
    import_as: Ident,
    only_type_namespace: bool,
}

impl NaiveImport {
    pub fn new(
        path: ImportTargetPath,
        visibility: Visibility,
        import_as: Option<Ident>,
        only_type_namespace: bool,
        span: Span,
    ) -> anyhow::Result<Self> {
        let import_as = if let Some(import_as) = import_as {
            import_as
        } else {
            path.segments
                .last()
                .ok_or_else(|| {
                    Error::single(
                        ErrorId::UnnamedImport,
                        &span,
                        "imports need to be explicitly named".into(),
                        "unnamed import".into(),
                    )
                })?
                .clone()
        };

        if import_as == "self" {
            return Err(Error::single(
                ErrorId::UnnamedImport,
                &import_as,
                "imports need to be explicitly named".into(),
                "unnamed import".into(),
            )
            .into());
        }

        if path.starts_with_colon && path.segments.is_empty() {
            if path.ends_with_wildcard {
                return Err(Error::single(
                    ErrorId::ExternPreludeWildcardImport,
                    &span,
                    "cannot glob-import all possible crates".into(),
                    "wildcard import from extern prelude".into(),
                )
                .into());
            } else {
                return Err(Error::single(
                    ErrorId::ExternPreludeImport,
                    &span,
                    "extern prelude cannot be imported".into(),
                    "extern prelude import".into(),
                )
                .into());
            }
        }

        Ok(Self {
            path,
            visibility,
            import_as,
            only_type_namespace,
        })
    }

    pub fn import_as(&self) -> &Ident {
        &self.import_as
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
    span: Span,
    in_group: bool,
    visibility: &Visibility,
    prefix: &ImportTargetPath,
) -> anyhow::Result<Vec<NaiveImport>> {
    let mut path = prefix.clone();
    if ident == "self" && in_group {
        Ok(vec![NaiveImport::new(
            path,
            visibility.clone(),
            import_as.cloned(),
            true,
            span,
        )?])
    } else {
        path.segments.push(ident.clone());
        Ok(vec![NaiveImport::new(
            path,
            visibility.clone(),
            import_as.cloned(),
            false,
            span,
        )?])
    }
}

pub fn flatten_imports(
    use_tree: &syn::UseTree,
    in_group: bool,
    visibility: &Visibility,
    prefix: &ImportTargetPath,
) -> anyhow::Result<Vec<NaiveImport>> {
    match use_tree {
        syn::UseTree::Path(path) => {
            let mut prefix = prefix.clone();
            prefix.segments.push(path.ident.clone());
            flatten_imports(&path.tree, false, visibility, &prefix)
        }
        syn::UseTree::Name(name) => flatten_single_import(
            &name.ident,
            None,
            use_tree.span(),
            in_group,
            visibility,
            prefix,
        ),
        syn::UseTree::Rename(rename) => flatten_single_import(
            &rename.ident,
            Some(&rename.rename),
            use_tree.span(),
            in_group,
            visibility,
            prefix,
        ),
        syn::UseTree::Glob(_) => {
            let mut path = prefix.clone();
            path.ends_with_wildcard = true;
            Ok(vec![NaiveImport::new(
                path,
                visibility.clone(),
                None,
                true,
                use_tree.span(),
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

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum ResolveState {
    Unknown,
    Resolved(ResolvedPath),
}

#[derive(Debug, Clone)]
pub struct ImportTargetPath {
    /// Import starts with `::`
    pub starts_with_colon: bool,
    /// Path segments (always non-empty)
    pub segments: Vec<Ident>,
    /// Import is a glob import
    pub ends_with_wildcard: bool,
}

impl Display for ImportTargetPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.starts_with_colon {
            write!(f, "::")?;
        }
        write!(f, "{}", self.segments.iter().join("::"))?;
        if self.ends_with_wildcard {
            write!(f, "::*")?;
        }
        Ok(())
    }
}

impl ImportTargetPath {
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

#[derive(Debug)]
pub struct Import {
    /// Path of the items to import.
    pub target: ImportTargetPath,
    /// Visibility of the import itself.
    pub visibility: Visibility,
    /// Identificator, under which the import is visible in the current scope.
    /// It may be different from the last component of the target path if the
    /// `use <path> as <ident>` construction is used.
    pub ident: Ident,
    /// State of the name resolution across all the namespaces.
    pub resolve_state: BTreeMap<NamespaceKind, ResolveState>,
}

#[derive(Debug)]
pub struct Imports {
    pub named: Vec<Import>,
    #[expect(dead_code)]
    glob: Vec<()>, // TODO
}

impl Imports {
    pub fn new() -> Self {
        Imports {
            named: Vec::new(),
            glob: Vec::new(),
        }
    }
}

struct ImportResolveResult {
    import_index: usize,
    namespace: NamespaceKind,
    resolved_path: ResolvedPath,
}

fn resolve_imports_once_in_scope(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    return_resolve_errors: bool,
) -> anyhow::Result<Vec<(ScopePath, Vec<ImportResolveResult>)>> {
    let scope = context.scopes.get(scope_path)?;
    let mut resolved_in_scope = Vec::new();
    let mut errors = Errors::new();
    for (import_index, import) in scope.imports.named.iter().enumerate() {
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
                Ok(_) => bail!("expected resolve_import to fail because it failed before"),
                Err(err) => match err.downcast::<Error>() {
                    Ok(err) => errors.push(err),
                    Err(err) => return Err(err),
                },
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
        let result = resolve_imports_once_in_scope(context, &scope_path, return_resolve_errors);
        match result {
            Ok(imports) => resolved.extend(imports),
            Err(err) => {
                if return_resolve_errors {
                    match err.downcast::<Errors>() {
                        Ok(err) => errors.extend(err),
                        Err(err) => match err.downcast::<Error>() {
                            Ok(err) => errors.push(err),
                            Err(err) => return Err(err),
                        },
                    }
                } else {
                    return Err(err);
                }
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }
    Ok(resolved)
}

pub fn resolve_imports(
    context: &mut InterpreterContext,
    package_id: &PackageId,
) -> anyhow::Result<()> {
    let root_scope = ScopePath::new_package_root(package_id.clone());
    loop {
        let resolved = resolve_imports_once_in_scope(context, &root_scope, false)?;
        if resolved.is_empty() {
            break;
        }
        for (scope_path, resolved_imports) in resolved {
            let scope = context.scopes.get_mut(&scope_path)?;
            for resolved_import in resolved_imports {
                let import = &mut scope.imports.named[resolved_import.import_index];
                if !import.target.ends_with_wildcard && import.ident != "_" {
                    match resolved_import.resolved_path.clone() {
                        ResolvedPath::TypeNamespaceItem(kind) => {
                            ensure!(
                                resolved_import.namespace == NamespaceKind::Type,
                                "namespace kind mismatch"
                            );
                            tracing::trace!(
                                "resolved Type import {}\n  -> {:?}\n",
                                import.target,
                                kind
                            );
                            scope.type_namespace_stage1.add(
                                &import.ident,
                                TypeNamespaceStage1Item {
                                    visibility: import.visibility.clone(),
                                    kind,
                                },
                            )?;
                            tracing::trace!(
                                "imported type item {} to scope {}",
                                import.ident,
                                scope_path
                            );
                        }
                        ResolvedPath::ValueNamespaceItem(kind) => {
                            ensure!(
                                resolved_import.namespace == NamespaceKind::Value,
                                "namespace kind mismatch"
                            );
                            tracing::trace!("resolved Value import {:?}\n  -> {:?}", import, kind);
                            scope.value_namespace_stage1.add(
                                &import.ident,
                                ValueNamespaceStage1Item {
                                    visibility: import.visibility.clone(),
                                    kind,
                                },
                            )?;
                        }
                        ResolvedPath::MacroNamespaceItem(item) => {
                            ensure!(
                                resolved_import.namespace == NamespaceKind::Macro,
                                "namespace kind mismatch"
                            );
                            tracing::trace!("resolved Macro import {:?}\n  -> {:?}", import, item);
                            if scope
                                .macro_namespace_stage1
                                .get(&import.ident)
                                .is_some_and(|old| {
                                    old.is_macro_rules_item && old.parent_scope == item.parent_scope
                                })
                            {
                                // Allow shadowing the macro with re-export of itself.
                                scope.macro_namespace_stage1.remove(&import.ident)?;
                            }
                            scope.macro_namespace_stage1.add(
                                &import.ident,
                                MacroNamespaceStage1Item {
                                    visibility: import.visibility.clone(),
                                    is_macro_rules_item: false,
                                    parent_scope: item.parent_scope,
                                    ident: item.ident,
                                },
                            )?;
                        }
                    }
                }
                import.resolve_state.insert(
                    resolved_import.namespace,
                    ResolveState::Resolved(resolved_import.resolved_path),
                );
            }
        }
    }
    resolve_imports_once_in_scope(context, &root_scope, true)?;
    Ok(())
}

fn resolve_import(
    context: &InterpreterContext,
    import_scope_path: &ScopePath,
    target: &ImportTargetPath,
    namespace: NamespaceKind,
    return_resolve_errors: bool,
) -> anyhow::Result<ResolveState> {
    match resolve_path(context, import_scope_path, &target.to_syn_path(), namespace) {
        Ok(output) => {
            tracing::trace!(
                "resolved import\nscope: {import_scope_path}\ntarget: {target}\nnamespace: {namespace:?}\noutput: {output:?}\n"
            );
            Ok(ResolveState::Resolved(output))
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
