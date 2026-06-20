use {
    crate::{
        context::InterpreterContext,
        definitions::{
            ConstDefinition, EnumDefinition, EnumVariantDefinition, FunctionDefinition,
            ModuleDefinition, StructDefinition,
        },
        error::{Error, ErrorId},
        method::Method,
        name_resolver::{EnumVariantPath, ResolvedPath, resolve_path},
        source::{Source, SourceId, SourceKind},
        span::{SpanExt, parse_tokens},
        trait_::{TraitDefinition, TraitImpl},
        type_::Type,
    },
    anyhow::{Context, bail, ensure},
    derive_more::From,
    proc_macro2::Span,
    std::{
        cmp::Ordering,
        collections::{BTreeMap, btree_map},
        fmt::Display,
        hash::Hash,
        ops::Range,
        sync::LazyLock,
    },
    strum::EnumIter,
    syn::{Ident, spanned::Spanned},
};

/// Unique identifier of a package (current crate or dependency crate),
/// as provided by cargo.
///
/// Examples:
/// * `"https://github.com/rust-lang/crates.io-index#bitflags@1.0.4"`
/// * `"file:///path/to/my-package#0.1.0"`
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PackageId {
    id: String,
    display: String,
}

pub static DEFAULT_PACKAGE_ID: LazyLock<PackageId> = LazyLock::new(|| PackageId {
    id: "rintr://default".into(),
    display: "crate".into(),
});
pub static LANGUAGE_PRELUDE_PACKAGE_ID: LazyLock<PackageId> = LazyLock::new(|| PackageId {
    id: "rintr://lang".into(),
    display: String::new(),
});
pub static CORE_PACKAGE_ID: LazyLock<PackageId> = LazyLock::new(|| PackageId {
    id: "rintr://core".into(),
    display: "core".into(),
});
pub static ALLOC_PACKAGE_ID: LazyLock<PackageId> = LazyLock::new(|| PackageId {
    id: "rintr://alloc".into(),
    display: "alloc".into(),
});
pub static STD_PACKAGE_ID: LazyLock<PackageId> = LazyLock::new(|| PackageId {
    id: "rintr://std".into(),
    display: "std".into(),
});

impl PackageId {
    #[allow(dead_code)]
    pub fn new(id: String, display: String) -> Self {
        Self { id, display }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn display(&self) -> &str {
        &self.display
    }

    pub fn new_ephemeral(crate_name: &str) -> Self {
        Self::new(format!("rintr://ephemeral/{crate_name}"), crate_name.into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UnnamedScopeId {
    byte_range: Range<usize>,
    source: Option<SourceId>,
}

impl UnnamedScopeId {
    pub fn from_spanned<T: Spanned>(spanned: &T) -> Self {
        Self::from_span(spanned.span())
    }
    pub fn from_span(span: Span) -> Self {
        Self {
            byte_range: span.byte_range(),
            source: span.source().map(|s| s.id()),
        }
    }
}

impl PartialOrd for UnnamedScopeId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for UnnamedScopeId {
    fn cmp(&self, other: &Self) -> Ordering {
        match self.byte_range.start.cmp(&other.byte_range.start) {
            Ordering::Equal => {}
            ord => return ord,
        }
        match self.byte_range.end.cmp(&other.byte_range.end) {
            Ordering::Equal => {}
            ord => return ord,
        }
        self.source.cmp(&other.source)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScopeKind {
    PackageRoot,
    Module,
    Impl,
    Function,
    Closure,
    Block,
    Trait,
    Type,
    MatchArm,
    ForLoop,
    IfThen,
    WhileLoop,
}

impl From<&'_ ScopePathComponent> for ScopeKind {
    fn from(value: &'_ ScopePathComponent) -> Self {
        match value {
            ScopePathComponent::Module(_) => Self::Module,
            ScopePathComponent::Impl(_) => Self::Impl,
            ScopePathComponent::Function(_) => Self::Function,
            ScopePathComponent::Closure(_) => Self::Closure,
            ScopePathComponent::Block(_) => Self::Block,
            ScopePathComponent::Trait(_) => Self::Trait,
            ScopePathComponent::Type(_) => Self::Type,
            ScopePathComponent::MatchArm(_) => Self::MatchArm,
            ScopePathComponent::ForLoop(_) => Self::ForLoop,
            ScopePathComponent::IfThen(_) => Self::IfThen,
            ScopePathComponent::WhileLoop(_) => Self::WhileLoop,
        }
    }
}

/// Note: some items (e.g. `let` bindings) have limited scope within the scope.
/// Currently we're not creating an explicit `Scope` for each of them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ScopePathComponent {
    /// Scope introduced by a module (`mod name { ... }` or `mod name;`).
    Module(Ident),
    /// Scope introduced by a type.
    Type(Ident),
    /// Scope introduced by an `impl` block
    /// (`impl T { ... }` or `impl Tr for T { ... }`).
    /// Note: associated consts within `impl` blocks are placed in the
    /// owning type's scope, not in the `impl` block scope.
    Impl(UnnamedScopeId),
    /// Scope introduced by a function declaration (`fn x() { ... }`).
    /// It contains the function's arguments.
    Function(Ident),
    /// Scope introduced by a closure declaration (`|a| { ... }`).
    /// It contains the closure's arguments.
    Closure(UnnamedScopeId),
    /// Scope introduced by a match arm.
    /// It contains the bindings introduced in the pattern.
    MatchArm(UnnamedScopeId),
    /// Scope introduced by a for loop.
    /// It contains binding(s) introduced at the beginning of the for loop.
    ForLoop(UnnamedScopeId),
    /// Scope for the condition and then branch of an if expression.
    /// It contains bindings introduced in the condition.
    /// Note: else branch is a separate Block scope.
    IfThen(UnnamedScopeId),
    /// Scope introduced by a while loop.
    /// It contains binding(s) introduced in the condition of the loop.
    WhileLoop(UnnamedScopeId),
    /// Scope introduced by an unnamed block (`{ ... }`), unless it's a part of
    /// a syntax node covered by the above variants.
    Block(UnnamedScopeId),
    /// Scope introduced by a trait declaration.
    Trait(Ident),
}

impl ScopePathComponent {
    pub fn impl_(impl_: &syn::ItemImpl) -> Self {
        ScopePathComponent::Impl(UnnamedScopeId::from_spanned(impl_))
    }
    pub fn closure(closure: &syn::ExprClosure) -> Self {
        ScopePathComponent::Closure(UnnamedScopeId::from_spanned(closure))
    }
    pub fn match_arm(arm: &syn::Arm) -> Self {
        ScopePathComponent::MatchArm(UnnamedScopeId::from_spanned(arm))
    }
    pub fn for_loop(for_loop: &syn::ExprForLoop) -> Self {
        ScopePathComponent::ForLoop(UnnamedScopeId::from_spanned(for_loop))
    }
    pub fn if_then(if_: &syn::ExprIf) -> Self {
        let cond_span = if_.cond.span();
        ScopePathComponent::IfThen(UnnamedScopeId::from_span(
            cond_span.join(if_.then_branch.span()).unwrap_or(cond_span),
        ))
    }
    pub fn while_(while_: &syn::ExprWhile) -> Self {
        ScopePathComponent::WhileLoop(UnnamedScopeId::from_spanned(while_))
    }
    pub fn block(block: &syn::Block) -> Self {
        ScopePathComponent::Block(UnnamedScopeId::from_spanned(block))
    }
}

impl ScopePathComponent {
    #[must_use]
    pub fn is_module(&self) -> bool {
        matches!(self, Self::Module(..))
    }
}

#[derive(Debug, Clone, From)]
pub enum TypeNamespaceItem {
    Module(ModuleDefinition),
    Enum(EnumDefinition),
    Struct(StructDefinition),
    Trait(TraitDefinition),
    EnumVariant(EnumVariantDefinition),
}

impl TypeNamespaceItem {
    #[expect(dead_code)]
    pub fn description_for_error(&self) -> String {
        match self {
            TypeNamespaceItem::Module(definition) => {
                let scope_path = &definition.scope_path;
                if scope_path.is_package_root() {
                    if scope_path.package_id().display() == "crate" {
                        "crate root module".to_owned()
                    } else {
                        format!("crate `{}`", scope_path.package_id().display())
                    }
                } else {
                    format!("module `{scope_path}`")
                }
            }
            TypeNamespaceItem::Struct(type_) => format!("{type_}"),
            TypeNamespaceItem::Enum(type_) => format!("{type_}"),
            TypeNamespaceItem::Trait(trait_) => {
                format!("trait `{}`", trait_.syn_item.ident)
            }
            TypeNamespaceItem::EnumVariant(variant) => {
                format!(
                    "enum variant `{}::{}`",
                    variant.enum_().ident(),
                    variant.ident()
                )
            }
        }
    }

    #[expect(dead_code)]
    pub fn as_module(&self) -> Option<&ModuleDefinition> {
        if let Self::Module(v) = self {
            Some(v)
        } else {
            None
        }
    }

    #[expect(dead_code)]
    pub fn as_enum(&self) -> Option<&EnumDefinition> {
        if let Self::Enum(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_struct(&self) -> Option<&StructDefinition> {
        if let Self::Struct(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_enum_variant(&self) -> Option<&EnumVariantDefinition> {
        if let Self::EnumVariant(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_trait(&self) -> Option<&TraitDefinition> {
        if let Self::Trait(v) = self {
            Some(v)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
pub enum TypeNamespaceStage1Item {
    ExternCrate(Ident),
    Module(ScopePath),
    Enum(ScopePath),
    Struct(ScopePath),
    PrimitiveType(Type),
    Trait(ScopePath),
    TypeAlias(ScopePath),
    EnumVariant(EnumVariantPath),
}

impl TypeNamespaceStage1Item {
    pub fn description_for_error(&self) -> String {
        match self {
            TypeNamespaceStage1Item::Module(scope_path) => {
                if scope_path.is_package_root() {
                    if scope_path.package_id().display() == "crate" {
                        "crate root module".to_owned()
                    } else {
                        format!("crate `{}`", scope_path.package_id().display())
                    }
                } else {
                    format!("module `{scope_path}`")
                }
            }
            TypeNamespaceStage1Item::Struct(scope_path) => format!("struct `{scope_path}`"),
            TypeNamespaceStage1Item::Enum(scope_path) => format!("enum `{scope_path}`"),
            TypeNamespaceStage1Item::PrimitiveType(type_) => {
                format!("primitive type `{type_}`")
            }
            TypeNamespaceStage1Item::Trait(scope_path) => {
                format!("trait `{scope_path}`")
            }
            TypeNamespaceStage1Item::EnumVariant(variant) => {
                format!("enum variant `{}::{}`", variant.enum_scope, variant.variant)
            }
            TypeNamespaceStage1Item::ExternCrate(ident) => format!("extern crate {ident}"),
            TypeNamespaceStage1Item::TypeAlias(scope_path) => format!("type alias {scope_path}"),
        }
    }
}

#[derive(Debug, Clone, From)]
pub enum ValueNamespaceItem {
    Function(Box<FunctionDefinition>),
    /// Unit struct (`struct A`).
    UnitStruct(StructDefinition),
    /// Unit variant (`enum X { A, B }`).
    UnitVariant(EnumVariantDefinition),
    /// `const` binding
    Const(ConstDefinition),
}

impl ValueNamespaceItem {
    pub fn as_function(&self) -> Option<&FunctionDefinition> {
        if let Self::Function(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn description_for_error(&self) -> String {
        match self {
            ValueNamespaceItem::Function(definition) => {
                format!("function `{}`", definition.ident)
            }
            ValueNamespaceItem::UnitStruct(definition) => {
                format!("struct `{}`", definition.ident())
            }
            ValueNamespaceItem::Const(definition) => {
                format!("const `{}`", definition.ident())
            }
            ValueNamespaceItem::UnitVariant(variant) => {
                format!(
                    "enum variant `{}::{}`",
                    variant.enum_().ident(),
                    variant.ident()
                )
            }
        }
    }

    pub fn ident(&self) -> &Ident {
        match self {
            ValueNamespaceItem::Function(v) => &v.ident,
            ValueNamespaceItem::UnitStruct(v) => v.ident(),
            ValueNamespaceItem::UnitVariant(v) => v.ident(),
            ValueNamespaceItem::Const(v) => v.ident(),
        }
    }
}

impl From<FunctionDefinition> for ValueNamespaceItem {
    fn from(value: FunctionDefinition) -> Self {
        Self::Function(Box::new(value))
    }
}

#[derive(Debug, Clone)]
pub enum ValueNamespaceStage1Item {
    Function(ScopePath),
    /// Unit or function-like struct (`struct A`).
    Struct(ScopePath),
    /// Unit or function-like variant (`enum X { A, B }`).
    Variant(EnumVariantPath),
    /// `const` binding
    Const {
        parent_scope: ScopePath,
        ident: Ident,
    },
    /// `static` binding
    Static {
        parent_scope: ScopePath,
        ident: Ident,
    },
}

impl ValueNamespaceStage1Item {
    pub fn description_for_error(&self) -> String {
        match self {
            ValueNamespaceStage1Item::Function(scope_path) => {
                format!("function `{scope_path}`")
            }
            ValueNamespaceStage1Item::Struct(scope_path) => {
                format!("struct `{scope_path}`")
            }
            ValueNamespaceStage1Item::Const { ident, .. } => {
                format!("const `{ident}`")
            }
            ValueNamespaceStage1Item::Static { ident, .. } => {
                format!("static `{ident}`")
            }
            ValueNamespaceStage1Item::Variant(variant) => {
                format!("enum variant `{}::{}`", variant.enum_scope, variant.variant)
            }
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
                match resolved_import.resolved_path.clone() {
                    ResolvedPath::TypeNamespaceItem(item) => {
                        ensure!(
                            resolved_import.namespace == NamespaceKind::Type,
                            "namespace kind mismatch"
                        );
                        scope.type_namespace_stage1.add(&import.ident, item)?;
                    }
                    ResolvedPath::ValueNamespaceItem(item) => {
                        ensure!(
                            resolved_import.namespace == NamespaceKind::Value,
                            "namespace kind mismatch"
                        );
                        scope.value_namespace_stage1.add(&import.ident, item)?;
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
        Ok(output) => Ok(ResolveState::Resolved(output)),
        Err(e) => {
            if return_resolve_errors {
                Err(e)
            } else {
                Ok(ResolveState::Unknown)
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Namespace<ItemType> {
    items: BTreeMap<Ident, ItemType>,
}

impl<ItemType> Namespace<ItemType> {
    pub fn new() -> Self {
        Self {
            items: BTreeMap::new(),
        }
    }

    pub fn add(&mut self, ident: &Ident, item: impl Into<ItemType>) -> anyhow::Result<()> {
        match self.items.entry(ident.clone()) {
            btree_map::Entry::Occupied(entry) => Err(Error::new(
                ErrorId::DuplicateName,
                ident,
                format!("the name `{}` is defined multiple times", ident),
            )
            .with_detail(
                &entry.key().span(),
                format!("previous definition of `{}` here", entry.key()),
            )
            .with_detail(ident, format!("`{}` redefined here", ident))
            .into()),
            btree_map::Entry::Vacant(entry) => {
                entry.insert(item.into());
                Ok(())
            }
        }
    }

    pub fn get(&self, ident: &Ident) -> Option<&ItemType> {
        self.items.get(ident)
    }

    pub fn all(&self) -> impl Iterator<Item = &ItemType> {
        self.items.values()
    }
}

/// See also: [Namespaces reference](https://doc.rust-lang.org/reference/names/namespaces.html)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, EnumIter, Hash)]
pub enum NamespaceKind {
    Type,
    Value,
    Macro,
}

impl NamespaceKind {
    pub fn text_for_error(&self) -> &str {
        match self {
            NamespaceKind::Type => "type namespace item",
            NamespaceKind::Value => "value namespace item",
            NamespaceKind::Macro => "macro",
        }
    }
}

#[derive(Debug)]
pub struct Scope {
    pub ident: Option<Ident>,
    pub path: ScopePath,
    pub type_namespace: Namespace<TypeNamespaceItem>,
    pub value_namespace: Namespace<ValueNamespaceItem>,
    pub imports: Imports,
    /// TODO: impls, extern crates, ...
    #[expect(dead_code)]
    pub kind: ScopeKind,
    pub child_scopes: BTreeMap<ScopePathComponent, Scope>,

    pub type_namespace_stage1: Namespace<TypeNamespaceStage1Item>,
    pub value_namespace_stage1: Namespace<ValueNamespaceStage1Item>,
}

impl Scope {
    pub fn new(ident: Option<Ident>, path: ScopePath, kind: ScopeKind) -> Self {
        Self {
            ident,
            path,
            kind,
            type_namespace: Namespace::new(),
            value_namespace: Namespace::new(),
            imports: Imports::new(),
            child_scopes: BTreeMap::new(),
            type_namespace_stage1: Namespace::new(),
            value_namespace_stage1: Namespace::new(),
        }
    }
}

#[derive(Debug)]
pub struct PackageScopes {
    /// Virtual module definition of the root module (usually the content of
    /// `lib.rs` or `main.rs`).
    root_module: ModuleDefinition,
    /// Scope of `lib.rs` or `main.rs` (available as `crate` within the crate itself).
    /// It contains all child scopes within.
    root_scope: Scope,
    /// Names available as `::crate_name` within this crate.
    extern_prelude: BTreeMap<String, PackageId>,
    /// Methods declared within this package.
    /// The key is `(receiver_type, ident)`.
    /// Methods can only be declared for a receiver type
    /// that belongs to the current package.
    methods: BTreeMap<(Type, String), Method>,
    /// Trait implementations contained within this package.
    /// The key is the type that implements the trait.
    /// Trait implementations follow the orphan rule:
    /// either the trait or at least one of the types
    /// in the implementation is defined in the current crate.
    /// See [docs](https://doc.rust-lang.org/reference/items/implementations.html)
    /// for more specific rules.
    trait_impls: BTreeMap<Type, Vec<TraitImpl>>,
}

impl PackageScopes {
    pub fn new(package_id: PackageId) -> Self {
        let root_path = ScopePath::new_package_root(package_id.clone());
        let root_scope = Scope::new(None, root_path.clone(), ScopeKind::PackageRoot);
        Self {
            root_module: ModuleDefinition {
                scope_path: root_path,
                syn_item: None,
            },
            root_scope,
            extern_prelude: BTreeMap::new(),
            methods: BTreeMap::new(),
            trait_impls: BTreeMap::new(),
        }
    }
}

#[derive(Debug)]
pub struct Scopes(BTreeMap<PackageId, PackageScopes>);

// TODO: cheaper construction and cloning

/// Unique identifier of a scope.
///
/// Each crate has its own hierarchy of scopes. `PackageId` identifies the package
/// (crate instance) this scope belongs to.
///
/// For now, we consider each package to only have one target.
/// For the current crate, it's the target currently being executed.
/// For a dependency crate, it's the lib target.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScopePath {
    package_id: PackageId,
    components: Vec<ScopePathComponent>,
}

impl Display for ScopePath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", &self.package_id.display)?;
        for component in &self.components {
            write!(f, "::")?;
            match component {
                // TODO: prettier display for unnamed blocks
                ScopePathComponent::Module(ident) => write!(f, "{}", ident)?,
                ScopePathComponent::Impl(id) => write!(f, "{:?}", id)?,
                ScopePathComponent::Function(ident) => write!(f, "{}", ident)?,
                ScopePathComponent::Closure(id) => write!(f, "{:?}", id)?,
                ScopePathComponent::Block(id) => write!(f, "{:?}", id)?,
                ScopePathComponent::Trait(ident) => write!(f, "{}", ident)?,
                ScopePathComponent::Type(ident) => write!(f, "{}", ident)?,
                ScopePathComponent::MatchArm(id) => write!(f, "{:?}", id)?,
                ScopePathComponent::ForLoop(id) => write!(f, "{:?}", id)?,
                ScopePathComponent::IfThen(id) => write!(f, "{:?}", id)?,
                ScopePathComponent::WhileLoop(id) => write!(f, "{:?}", id)?,
            }
        }
        Ok(())
    }
}

impl ScopePath {
    /// Constructs a root scope of a package. In that package, `crate` keyword refers to this scope.
    ///
    /// Crate root contains items (e.g. modules, types, functions)
    /// declared directly on the top level of the main file (typically `lib.rs` or `main.rs`),
    /// as well as items brought in that scope by `use` statements.
    ///
    /// Note that it doesn't contain extern crates. Those can be referred to by starting
    /// a path with a crate name (e.g. `anyhow::Error`) or with `::` followed by a crate name
    /// (e.g. `::anyhow::Error`).
    pub fn new_package_root(package_id: PackageId) -> Self {
        Self {
            package_id,
            components: Vec::new(),
        }
    }

    pub fn join(&self, component: ScopePathComponent) -> Self {
        let mut path = self.clone();
        path.components.push(component);
        path
    }

    pub fn parent(&self) -> Option<Self> {
        let mut path = self.clone();
        path.components.pop()?;
        Some(path)
    }

    pub fn split_last(&self) -> Option<(Self, ScopePathComponent)> {
        let mut path = self.clone();
        let last = path.components.pop()?;
        Some((path, last))
    }

    pub fn package_root(&self) -> ScopePath {
        Self::new_package_root(self.package_id.clone())
    }

    /// Return the scope of the current module, or package root if there is no current module.
    pub fn current_module_or_root(&self) -> ScopePath {
        let mut path = self.clone();
        loop {
            let Some(last) = path.components.last() else {
                // Package root is considered a module
                return path;
            };
            match last {
                ScopePathComponent::Module(_) => {
                    return path;
                }
                ScopePathComponent::Impl(_)
                | ScopePathComponent::Function(_)
                | ScopePathComponent::Closure(_)
                | ScopePathComponent::Block(_)
                | ScopePathComponent::Trait(_)
                | ScopePathComponent::MatchArm(_)
                | ScopePathComponent::ForLoop(_)
                | ScopePathComponent::IfThen(_)
                | ScopePathComponent::WhileLoop(_)
                | ScopePathComponent::Type(_) => {
                    path.components.pop().expect("checked last() above");
                }
            }
        }
    }

    pub fn last(&self) -> Option<&ScopePathComponent> {
        self.components.last()
    }

    pub fn package_id(&self) -> &PackageId {
        &self.package_id
    }

    pub fn components(&self) -> &[ScopePathComponent] {
        &self.components
    }

    pub fn is_module(&self) -> bool {
        self.last().is_some_and(|c| c.is_module())
    }

    pub fn is_package_root(&self) -> bool {
        self.components.is_empty()
    }

    pub fn parse_std_module_path(path: &str) -> anyhow::Result<Self> {
        let tokens = parse_tokens(&Source::new(
            SourceKind::NamedFragment("<built-in>".into()),
            path.into(),
        ))
        .context("invalid path")?;
        let path: syn::Path = syn::parse2(tokens).context("invalid path")?;
        Self::parse_std_module_path_from_syn(&path)
    }

    pub fn parse_std_module_path_from_syn(path: &syn::Path) -> anyhow::Result<Self> {
        ensure!(
            path.segments.iter().all(|s| s.arguments.is_empty()),
            "unsupported path arguments"
        );
        let mut path_segments = path.segments.iter().map(|s| &s.ident);
        let crate_ = path_segments.next().context("empty scope")?;
        let package_id = match crate_.to_string().as_str() {
            "core" => CORE_PACKAGE_ID.clone(),
            "alloc" => ALLOC_PACKAGE_ID.clone(),
            "std" => STD_PACKAGE_ID.clone(),
            _ => bail!("unknown standard crate: {crate_:?}"),
        };
        let mut scope_path = ScopePath::new_package_root(package_id);
        for segment in path_segments {
            scope_path = scope_path.join(ScopePathComponent::Module(segment.clone()));
        }
        Ok(scope_path)
    }
}

impl Scopes {
    pub fn new(package_id: PackageId) -> Self {
        let package = PackageScopes::new(package_id.clone());
        Self([(package_id, package)].into_iter().collect())
    }

    pub fn get(&self, path: &ScopePath) -> anyhow::Result<&Scope> {
        let mut scope = &self
            .0
            .get(path.package_id())
            .with_context(|| format!("unknown package id: {:?}", path.package_id()))?
            .root_scope;
        for item in path.components() {
            scope = scope
                .child_scopes
                .get(item)
                .with_context(|| format!("scope {:?} not found in {:?}", item, scope.path))?;
        }
        Ok(scope)
    }

    pub fn get_mut(&mut self, path: &ScopePath) -> anyhow::Result<&mut Scope> {
        let mut scope = &mut self
            .0
            .get_mut(path.package_id())
            .with_context(|| format!("unknown package id: {:?}", path.package_id()))?
            .root_scope;
        for item in path.components() {
            scope = scope
                .child_scopes
                .get_mut(item)
                .with_context(|| format!("scope {:?} not found in {:?}", item, scope.path))?;
        }
        Ok(scope)
    }

    pub fn walker(&self, start_path: ScopePath) -> ScopeWalker<'_> {
        ScopeWalker {
            current_path: start_path,
            scopes: self,
        }
    }

    pub fn add_crate(&mut self, package_id: PackageId) -> anyhow::Result<()> {
        let entry = self.0.entry(package_id.clone());
        let btree_map::Entry::Vacant(entry) = entry else {
            bail!("package {package_id:?} already exists");
        };
        entry.insert(PackageScopes::new(package_id));
        Ok(())
    }

    pub fn add_dependency(
        &mut self,
        dependant: &PackageId,
        dependency: &PackageId,
        dependency_crate_name: &str,
    ) -> anyhow::Result<()> {
        ensure!(
            self.0.contains_key(dependency),
            "unknown package id: {dependency:?}"
        );
        let scope = self
            .0
            .get_mut(dependant)
            .with_context(|| format!("unknown package id: {dependant:?}"))?;
        let entry = scope.extern_prelude.entry(dependency_crate_name.to_owned());
        let btree_map::Entry::Vacant(entry) = entry else {
            bail!("package {dependant:?} already has a dependency named {dependency_crate_name:?}");
        };
        entry.insert(dependency.clone());
        Ok(())
    }

    pub fn add(
        &mut self,
        parent_scope_path: &ScopePath,
        path_component: ScopePathComponent,
        span: &impl Spanned,
    ) -> anyhow::Result<ScopePath> {
        let ident = match &path_component {
            ScopePathComponent::Module(ident)
            | ScopePathComponent::Type(ident)
            | ScopePathComponent::Function(ident)
            | ScopePathComponent::Trait(ident) => Some(ident.clone()),
            ScopePathComponent::Impl(_)
            | ScopePathComponent::Closure(_)
            | ScopePathComponent::MatchArm(_)
            | ScopePathComponent::ForLoop(_)
            | ScopePathComponent::IfThen(_)
            | ScopePathComponent::WhileLoop(_)
            | ScopePathComponent::Block(_) => None,
        };
        let new_scope_path = parent_scope_path.join(path_component.clone());
        let entry = self
            .get_mut(parent_scope_path)?
            .child_scopes
            .entry(path_component.clone());
        let entry = match entry {
            btree_map::Entry::Vacant(entry) => entry,
            btree_map::Entry::Occupied(entry) => {
                let ident = ident.context("attempted to create duplicate unnamed scope")?;
                let error = Error::new(
                    ErrorId::DuplicateName,
                    span,
                    format!("the name `{}` is defined multiple times", ident),
                );
                let error = if let Some(ident) = &entry.get().ident {
                    error
                        .with_detail(&ident, format!("previous definition of `{}` here", ident))
                        .with_detail(span, format!("`{}` redefined here", ident))
                } else {
                    error.with_detail(span, format!("`{}` redefined here", ident))
                };
                return Err(error.into());
            }
        };
        entry.insert(Scope::new(
            ident,
            new_scope_path.clone(),
            (&path_component).into(),
        ));
        Ok(new_scope_path)
    }

    // pub fn add_if_needed(
    //     &mut self,
    //     parent_scope_path: &ScopePath,
    //     path_component: ScopePathComponent,
    //     span: &impl Spanned,
    // ) -> anyhow::Result<ScopePath> {
    //     let new_scope_path = parent_scope_path.join(path_component.clone());
    //     let entry = self
    //         .get_mut(parent_scope_path)?
    //         .child_scopes
    //         .entry(path_component.clone());
    //     let kind = ScopeKind::from(&path_component);
    //     match entry {
    //         btree_map::Entry::Vacant(entry) => {
    //             entry.insert(Scope::new(new_scope_path.clone(), kind));
    //             Ok(new_scope_path)
    //         }
    //         btree_map::Entry::Occupied(entry) => {
    //             if entry.get().kind == kind {
    //                 Ok(new_scope_path)
    //             } else {
    //                 Err(Error::single(
    //                     ErrorId::DuplicateName,
    //                     span,
    //                     format!(
    //                         "{:?} already exists in `{:?}`",
    //                         path_component, parent_scope_path
    //                     ),
    //                     "duplicate name".into(),
    //                 )
    //                 .into())
    //             }
    //         }
    //     }
    // }

    #[expect(dead_code)]
    pub fn module(&self, scope_path: &ScopePath) -> anyhow::Result<ModuleDefinition> {
        if let Some(parent) = scope_path.parent() {
            let parent_scope = self.get(&parent)?;
            let Some(ScopePathComponent::Module(ident)) = scope_path.last() else {
                bail!("invalid module path: last segment is not module");
            };
            let module = parent_scope
                .type_namespace
                .get(ident)
                .context("invalid module path: item not found")?;
            let TypeNamespaceItem::Module(module) = module else {
                bail!("invalid module path: not a module");
            };
            Ok(module.clone())
        } else {
            self.root_module(scope_path.package_id())
        }
    }

    pub fn root_module(&self, package_id: &PackageId) -> anyhow::Result<ModuleDefinition> {
        Ok(self
            .0
            .get(package_id)
            .context("unknown package id")?
            .root_module
            .clone())
    }

    pub fn extern_prelude(
        &self,
        package_id: &PackageId,
    ) -> anyhow::Result<&BTreeMap<String, PackageId>> {
        self.0
            .get(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))
            .map(|v| &v.extern_prelude)
    }

    pub fn add_method(&mut self, package_id: &PackageId, method: Method) -> anyhow::Result<()> {
        let package = self
            .0
            .get_mut(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))?;
        if let Some(receiver_type) = method.receiver_type() {
            let key = (receiver_type.clone(), method.name.to_string());
            match package.methods.entry(key) {
                btree_map::Entry::Vacant(entry) => {
                    entry.insert(method);
                }
                btree_map::Entry::Occupied(entry) => {
                    return Err(Error::new(
                        ErrorId::DuplicateName,
                        &method.name,
                        format!("duplicate definitions with name `{}`", method.name),
                    )
                    .with_detail(
                        &entry.get().name,
                        format!("other definition for `{}`", method.name),
                    )
                    .with_detail(
                        &method.name,
                        format!("duplicate definitions for `{}`", method.name),
                    )
                    .into());
                }
            };
        } else {
            // TODO: handle methods without receiver arg
        }
        Ok(())
    }

    pub fn add_trait_impl(
        &mut self,
        package_id: &PackageId,
        trait_impl: TraitImpl,
    ) -> anyhow::Result<()> {
        let package = self
            .0
            .get_mut(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))?;
        // TODO: check impl conflicts
        package
            .trait_impls
            .entry(trait_impl.type_.clone())
            .or_default()
            .push(trait_impl);
        Ok(())
    }

    pub fn method<'a>(
        &'a self,
        package_id: &PackageId,
        receiver_type_: &Type,
        method_name: &Ident,
    ) -> anyhow::Result<Option<&'a Method>> {
        let package = self
            .0
            .get(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))?;
        Ok(package
            .methods
            .get(&(receiver_type_.clone(), method_name.to_string())))
    }

    pub fn trait_impls<'a>(
        &'a self,
        package_id: &PackageId,
        type_: &Type,
    ) -> anyhow::Result<impl Iterator<Item = &'a TraitImpl>> {
        let package = self
            .0
            .get(package_id)
            .with_context(|| format!("unknown package id: {package_id:?}"))?;
        Ok(package
            .trait_impls
            .get(type_)
            .map(|v| &v[..])
            .unwrap_or(&[])
            .iter())
    }
}

pub struct ScopeWalker<'a> {
    current_path: ScopePath,
    scopes: &'a Scopes,
}

impl<'a> ScopeWalker<'a> {
    pub fn current(&self) -> anyhow::Result<&Scope> {
        self.scopes.get(&self.current_path)
    }

    pub fn go_to_parent(&mut self) -> bool {
        let new_path = self.current_path.parent();
        let ok = new_path.is_some();
        if let Some(new_path) = new_path {
            self.current_path = new_path;
        }
        ok
    }

    pub fn current_path(&self) -> &ScopePath {
        &self.current_path
    }
}

#[cfg(test)]
mod tests {
    use {super::*, proc_macro2::Span};

    #[test]
    fn test_scope_path_parent() {
        let root_path = ScopePath::new_package_root(PackageId::new("test".into(), "test".into()));
        let path = root_path.join(ScopePathComponent::Module(Ident::new(
            "test",
            Span::call_site(),
        )));

        let parent = path.parent();
        assert_eq!(parent, Some(root_path));

        let root_parent = parent.unwrap().parent();
        assert_eq!(root_parent, None);
    }
}
