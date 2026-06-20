use {
    crate::{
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
