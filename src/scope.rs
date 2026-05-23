use {crate::context::EnumDef, proc_macro2::Span, std::collections::HashMap, syn::Ident};

/// Unique identifier of a package (current crate or dependency crate),
/// as provided by cargo.
///
/// Examples:
/// * "https://github.com/rust-lang/crates.io-index#bitflags@1.0.4"
/// * "file:///path/to/my-package#0.1.0"
pub struct PackageId(String);

pub enum ScopeKind {
    /// Root scope of a crate (::).
    /// Each crate has its own hierarchy of scopes.
    /// For now, we consider each package to only have one target.
    /// For current crate, it's the target currently being executed.
    /// For dependency crate, it's the lib target.
    Crate(PackageId),
    /// Crate bound in scope by explicit `extern crate` or by declaring it
    /// as a dependency in `Cargo.toml`.
    ExternCrate {
        /// Identifier of the crate.
        package_id: PackageId,
        /// Name of the exposed binding. Usually the same as crate name,
        /// but can be different.
        name: Ident,
    },
    /// Scope introduced by a module (`mod name { ... }` or `mod name;`).
    Module(Ident),
    /// Scope introduced by a function declaration (`fn x() { ... }`).
    Function(Ident),
    /// Scope introduced by a closure declaration (`|a| { ... }`).
    Closure(Span),
    /// Scope introduced by a block (`{ ... }`), function body,
    /// `for`, `while`, `loop`, `if`, `else` keywords, match arms.
    /// Note: some items (e.g. `let` bindings) have limited scope within the block.
    /// Currently we're not creating an explicit `Scope` for each of them.
    Block(Span),
}

pub struct Scope {
    pub kind: ScopeKind,
    pub child_scopes: Vec<Scope>,
    pub type_defs: HashMap<Ident, EnumDef>,
}
