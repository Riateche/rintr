use {
    crate::{
        PackageId,
        definitions::{
            ConstDefinition, EnumDefinition, EnumVariantDefinition, FunctionDefinition,
            ModuleDefinition, StructDefinition,
        },
        error::{Error, ErrorId},
        name_resolver::EnumVariantPath,
        scope_path::ScopePath,
        trait_::TraitDefinition,
        type_::Type,
    },
    anyhow::ensure,
    derive_more::From,
    std::collections::{BTreeMap, btree_map},
    strum::EnumIter,
    syn::Ident,
};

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

#[derive(Debug, Clone, PartialEq)]
pub enum TypeNamespaceStage1ItemKind {
    ExternCrate(PackageId),
    Module(ScopePath),
    Enum(ScopePath),
    Struct(ScopePath),
    Union(ScopePath),
    PrimitiveType(Type),
    Trait(ScopePath),
    TypeAlias(ScopePath),
    EnumVariant(EnumVariantPath),
}

#[derive(Debug, Clone)]
pub struct TypeNamespaceStage1Item {
    pub kind: TypeNamespaceStage1ItemKind,
    pub visibility: Visibility,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Visibility {
    Public,
    Restricted(ScopePath),
}

impl Visibility {
    pub fn is_visible_in(&self, scope: &ScopePath) -> bool {
        match self {
            Visibility::Public => true,
            Visibility::Restricted(visible_area) => scope.is_within(visible_area),
        }
    }
}

impl TypeNamespaceStage1ItemKind {
    pub fn description_for_error(&self) -> String {
        match self {
            TypeNamespaceStage1ItemKind::Module(scope_path) => {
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
            TypeNamespaceStage1ItemKind::Struct(scope_path) => format!("struct `{scope_path}`"),
            TypeNamespaceStage1ItemKind::Union(scope_path) => format!("union `{scope_path}`"),
            TypeNamespaceStage1ItemKind::Enum(scope_path) => format!("enum `{scope_path}`"),
            TypeNamespaceStage1ItemKind::PrimitiveType(type_) => {
                format!("primitive type `{type_}`")
            }
            TypeNamespaceStage1ItemKind::Trait(scope_path) => {
                format!("trait `{scope_path}`")
            }
            TypeNamespaceStage1ItemKind::EnumVariant(variant) => {
                format!("enum variant `{}::{}`", variant.enum_scope, variant.variant)
            }
            TypeNamespaceStage1ItemKind::ExternCrate(target) => {
                format!("extern crate `{}`", target.display())
            }
            TypeNamespaceStage1ItemKind::TypeAlias(scope_path) => {
                format!("type alias {scope_path}")
            }
        }
    }
}

#[derive(Debug, Clone, From)]
pub enum ValueNamespaceItem {
    Function(FunctionDefinition),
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
                format!("function `{}`", definition.ident())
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
            ValueNamespaceItem::Function(v) => v.ident(),
            ValueNamespaceItem::UnitStruct(v) => v.ident(),
            ValueNamespaceItem::UnitVariant(v) => v.ident(),
            ValueNamespaceItem::Const(v) => v.ident(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ValueNamespaceStage1Item {
    pub kind: ValueNamespaceStage1ItemKind,
    pub visibility: Visibility,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ValueNamespaceStage1ItemKind {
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

impl ValueNamespaceStage1ItemKind {
    pub fn description_for_error(&self) -> String {
        match self {
            ValueNamespaceStage1ItemKind::Function(scope_path) => {
                format!("function `{scope_path}`")
            }
            ValueNamespaceStage1ItemKind::Struct(scope_path) => {
                format!("struct `{scope_path}`")
            }
            ValueNamespaceStage1ItemKind::Const { ident, .. } => {
                format!("const `{ident}`")
            }
            ValueNamespaceStage1ItemKind::Static { ident, .. } => {
                format!("static `{ident}`")
            }
            ValueNamespaceStage1ItemKind::Variant(variant) => {
                format!("enum variant `{}::{}`", variant.enum_scope, variant.variant)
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

    pub fn remove(&mut self, ident: &Ident) -> anyhow::Result<()> {
        let old = self.items.remove(ident);
        ensure!(old.is_some(), "namespace item not found: {ident}");
        Ok(())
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

#[derive(Debug, Clone, PartialEq)]
pub struct MacroNamespaceStage1Item {
    pub visibility: Visibility,
    pub parent_scope: ScopePath,
    pub ident: Ident,
    /// True if this is a macro defined with `macro_rules!`,
    /// not a nightly `macro` item and not a re-export.
    ///
    /// Unlike other items, `macro_rules!` items do not participate
    /// in path resolution unless you re-export them explicitly.
    pub is_macro_rules_item: bool,
}

impl MacroNamespaceStage1Item {
    pub fn description_for_error(&self) -> String {
        format!("macro `{}`", self.ident)
    }
}
