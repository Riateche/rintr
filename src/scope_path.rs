use {
    crate::{
        bail, ensure,
        error::{Context, ErrorLevel, Result},
        package_id::{
            ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, LANGUAGE_PRELUDE_PACKAGE_ID, PackageId,
            STD_PACKAGE_ID,
        },
        parser::parse_tokens,
        scope::UnnamedScopeId,
    },
    serde::{Deserialize, Serialize},
    std::{
        fmt::{self, Debug, Display, Formatter},
        iter::once,
        sync::{Arc, LazyLock},
    },
    syn::{Ident, spanned::Spanned},
};

/// Note: some items (e.g. `let` bindings) have limited scope within the scope.
/// Currently we're not creating an explicit `Scope` for each of them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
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
    MatchArm {
        scope_id: UnnamedScopeId,
        /// Disambiguation for branches generated from a try expression.
        branch_index: usize,
    },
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

impl Display for ScopePathComponent {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Module(ident) => write!(f, "Module({})", ident),
            Self::Type(ident) => write!(f, "Type({})", ident),
            Self::Impl(unnamed_scope_id) => write!(f, "Impl({})", unnamed_scope_id),
            Self::Function(ident) => write!(f, "Function({})", ident),
            Self::Closure(unnamed_scope_id) => write!(f, "Closure({})", unnamed_scope_id),
            Self::MatchArm {
                scope_id,
                branch_index,
            } => write!(
                f,
                "MatchArm({}{})",
                scope_id,
                if *branch_index > 0 {
                    format!(", {branch_index}")
                } else {
                    String::new()
                }
            ),
            Self::ForLoop(unnamed_scope_id) => write!(f, "ForLoop({})", unnamed_scope_id),
            Self::IfThen(unnamed_scope_id) => write!(f, "IfThen({})", unnamed_scope_id),
            Self::WhileLoop(unnamed_scope_id) => write!(f, "WhileLoop({})", unnamed_scope_id),
            Self::Block(unnamed_scope_id) => write!(f, "Block({})", unnamed_scope_id),
            Self::Trait(ident) => write!(f, "Trait({})", ident),
        }
    }
}

impl ScopePathComponent {
    pub fn impl_(impl_: &syn::ItemImpl) -> Self {
        ScopePathComponent::Impl(UnnamedScopeId::from_spanned(impl_))
    }
    pub fn closure(closure: &syn::ExprClosure) -> Self {
        ScopePathComponent::Closure(UnnamedScopeId::from_spanned(closure))
    }
    /// Scope of a match arm, or of one of the two branches a `?` desugars into.
    ///
    /// `branch_index` is what tells those two apart: they are generated from one `?`
    /// expression, so they share its span.
    pub fn match_arm(arm: &impl Spanned, branch_index: usize) -> Self {
        ScopePathComponent::MatchArm {
            scope_id: UnnamedScopeId::from_spanned(arm),
            branch_index,
        }
    }
    pub fn for_loop(for_loop: &syn::ExprForLoop) -> Self {
        ScopePathComponent::ForLoop(UnnamedScopeId::from_spanned(for_loop))
    }
    pub fn if_then(if_: &syn::ExprIf) -> Self {
        let cond_span = if_.cond.span();
        ScopePathComponent::IfThen(UnnamedScopeId::from_span(
            cond_span
                .join(&if_.then_branch.span())
                .as_ref()
                .unwrap_or(&cond_span),
        ))
    }
    pub fn while_(while_: &syn::ExprWhile) -> Self {
        ScopePathComponent::WhileLoop(UnnamedScopeId::from_spanned(while_))
    }
    pub fn block(block: &syn::Block) -> Self {
        ScopePathComponent::Block(UnnamedScopeId::from_spanned(block))
    }

    #[must_use]
    pub fn is_module(&self) -> bool {
        matches!(self, Self::Module(..))
    }
}

// TODO: cheaper construction and cloning

/// Unique identifier of a scope.
///
/// Each crate has its own hierarchy of scopes. `PackageId` identifies the package
/// (crate instance) this scope belongs to.
///
/// For now, we consider each package to only have one target.
/// For the current crate, it's the target currently being executed.
/// For a dependency crate, it's the lib target.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ScopePath {
    package_id: PackageId,
    /// Shared, never mutated in place: a path is cloned far more often than it is extended
    /// (path resolution clones one per candidate scope), and cloning the components meant an
    /// allocation plus a deep copy of every `Ident` and `Span` in them.
    #[serde(with = "serde_rc")]
    components: Arc<[ScopePathComponent]>,
}

/// Shared by every package-root path, so constructing one allocates nothing.
static NO_COMPONENTS: LazyLock<Arc<[ScopePathComponent]>> = LazyLock::new(|| Arc::from([]));

impl Debug for ScopePath {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        const VERBOSE_DEBUG: bool = false;
        if VERBOSE_DEBUG {
            f.debug_struct("ScopePath")
                .field("package_id", &self.package_id)
                .field("components", &self.components)
                .finish()
        } else {
            write!(f, "{}", self)
        }
    }
}

impl Display for ScopePath {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.package_id.display())?;
        for (i, component) in self.components.iter().enumerate() {
            if !(i == 0 && self.package_id == *LANGUAGE_PRELUDE_PACKAGE_ID) {
                write!(f, "::")?;
            }
            match component {
                // TODO: prettier display for unnamed blocks
                ScopePathComponent::Module(ident) => write!(f, "{}", ident)?,
                ScopePathComponent::Function(ident) => write!(f, "{}", ident)?,
                ScopePathComponent::Trait(ident) => write!(f, "{}", ident)?,
                ScopePathComponent::Type(ident) => write!(f, "{}", ident)?,
                ScopePathComponent::Closure(id) => write!(f, "Closure({})", id)?,
                ScopePathComponent::Impl(id) => write!(f, "Impl({})", id)?,
                ScopePathComponent::Block(id) => write!(f, "Block({})", id)?,
                ScopePathComponent::MatchArm {
                    scope_id,
                    branch_index,
                } => write!(
                    f,
                    "MatchArm({}{})",
                    scope_id,
                    if *branch_index > 0 {
                        format!(", {branch_index}")
                    } else {
                        String::new()
                    }
                )?,
                ScopePathComponent::ForLoop(id) => write!(f, "ForLoop({})", id)?,
                ScopePathComponent::IfThen(id) => write!(f, "IfThen({})", id)?,
                ScopePathComponent::WhileLoop(id) => write!(f, "WhileLoop({})", id)?,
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
            components: NO_COMPONENTS.clone(),
        }
    }

    /// Build a path from this one's package and the given components.
    fn with_components(&self, components: impl IntoIterator<Item = ScopePathComponent>) -> Self {
        Self {
            package_id: self.package_id.clone(),
            components: components.into_iter().collect(),
        }
    }

    /// Keep the first `len` components, sharing the allocation when nothing is dropped.
    fn truncated(&self, len: usize) -> Self {
        if len == self.components.len() {
            return self.clone();
        }
        self.with_components(self.components[..len].iter().cloned())
    }

    pub fn join(&self, component: ScopePathComponent) -> Self {
        Self {
            package_id: self.package_id.clone(),
            components: self
                .components
                .iter()
                .cloned()
                .chain(once(component))
                .collect(),
        }
    }

    pub fn parent(&self) -> Option<Self> {
        let len = self.components.len().checked_sub(1)?;
        Some(self.truncated(len))
    }

    pub fn split_last(&self) -> Option<(Self, ScopePathComponent)> {
        let (last, rest) = self.components.split_last()?;
        Some((self.with_components(rest.iter().cloned()), last.clone()))
    }

    pub fn package_root(&self) -> ScopePath {
        Self::new_package_root(self.package_id.clone())
    }

    /// Return the scope of the current module, or package root if there is no current module.
    pub fn current_module_or_root(&self) -> ScopePath {
        // Package root is considered a module, so an all-non-module path truncates to length 0.
        let len = self
            .components
            .iter()
            .rposition(ScopePathComponent::is_module)
            .map_or(0, |i| i + 1);
        self.truncated(len)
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

    pub fn parse_std_module_path(path: &str) -> Result<Self> {
        let tokens =
            parse_tokens("<built-in>", path).context(ErrorLevel::Detailed, "invalid path")?;
        let path: syn::Path = syn::parse2(tokens).context(ErrorLevel::Detailed, "invalid path")?;
        Self::parse_std_module_path_from_syn(&path)
    }

    pub fn parse_std_module_path_from_syn(path: &syn::Path) -> Result<Self> {
        ensure!(
            path.segments.iter().all(|s| s.arguments.is_empty()),
            ErrorLevel::Detailed,
            "unsupported path arguments"
        );
        let mut path_segments = path.segments.iter().map(|s| &s.ident);
        let crate_ = path_segments
            .next()
            .context(ErrorLevel::Detailed, "empty scope")?;
        let package_id = match crate_.to_string().as_str() {
            "core" => CORE_PACKAGE_ID.clone(),
            "alloc" => ALLOC_PACKAGE_ID.clone(),
            "std" => STD_PACKAGE_ID.clone(),
            _ => bail!(ErrorLevel::Detailed, "unknown standard crate: {crate_:?}"),
        };
        let mut scope_path = ScopePath::new_package_root(package_id);
        for segment in path_segments {
            scope_path = scope_path.join(ScopePathComponent::Module(segment.clone()));
        }
        Ok(scope_path)
    }

    pub fn is_ancestor_of(&self, other: &ScopePath) -> bool {
        self.package_id == other.package_id
            && self.components.len() <= other.components.len()
            && *self.components == other.components[..self.components.len()]
    }

    pub fn is_within(&self, other: &ScopePath) -> bool {
        other.is_ancestor_of(self)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnumVariantPath {
    pub enum_scope: ScopePath,
    pub variant: Ident,
}

impl Display for EnumVariantPath {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}::{}", self.enum_scope, self.variant)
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
