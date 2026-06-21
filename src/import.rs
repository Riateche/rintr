use {
    crate::{
        context::InterpreterContext,
        name_resolver::{ResolvedPath, resolve_path},
        namespace::{
            MacroNamespaceStage1Item, NamespaceKind, TypeNamespaceStage1Item,
            ValueNamespaceStage1Item, Visibility,
        },
        package_id::PackageId,
        scope_path::ScopePath,
    },
    anyhow::ensure,
    itertools::Itertools,
    std::{collections::BTreeMap, fmt::Display},
    syn::Ident,
};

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
            resolve_import(
                context,
                &scope.path,
                &import.target,
                NamespaceKind::Type,
                true,
            )?;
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
        resolved.extend(resolve_imports_once_in_scope(
            context,
            &scope_path,
            return_resolve_errors,
        )?);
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
                            scope.macro_namespace_stage1.add(
                                &import.ident,
                                MacroNamespaceStage1Item {
                                    visibility: import.visibility.clone(),
                                    ..item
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
