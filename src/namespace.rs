use {
    crate::{
        FastIndexMap, PackageId,
        definitions::{
            ConstItem, EnumItem, EnumVariantItem, EnumVariantValueItem, FunctionItem, Parameters,
            StaticItem, StructItem, StructValueItem, TraitAliasItem, TraitItem, TypeAliasItem,
            UnionItem,
        },
        ensure,
        error::{Error, ErrorId, ErrorLevel, Result},
        packages::Definitions,
        scope_path::ScopePath,
        type_::Type,
    },
    serde::{Deserialize, Serialize},
    strum::EnumIter,
    syn::Ident,
};

/// An item that participates in type namespace.
///
/// Note: type parameters do not participate in type namespace because
/// they cannot be imported and they do not conflict with type namespace
/// items even if they have the same names. For example, this is valid:
/// `enum X<T> { T(T), U }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TypeNamespaceItemKind {
    ExternCrate(PackageId),
    Module(ScopePath),
    Enum(EnumItem),
    Struct(StructItem),
    Union(UnionItem),
    PrimitiveType(Type),
    Trait(TraitItem),
    TraitAlias(TraitAliasItem),
    TypeAlias(TypeAliasItem),
    EnumVariant(EnumVariantItem),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypeNamespaceItem {
    pub kind: TypeNamespaceItemKind,
    pub visibility: Visibility,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

impl TypeNamespaceItemKind {
    pub fn description_for_error(&self) -> String {
        match self {
            TypeNamespaceItemKind::Module(scope_path) => {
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
            TypeNamespaceItemKind::Struct(item) => {
                format!("struct `{}`", item.struct_scope_path())
            }
            TypeNamespaceItemKind::Union(item) => item.description_for_error(),
            TypeNamespaceItemKind::Enum(item) => format!("enum `{}`", item.enum_scope_path()),
            TypeNamespaceItemKind::PrimitiveType(type_) => {
                format!("primitive type `{type_}`")
            }
            TypeNamespaceItemKind::Trait(item) => {
                format!("trait `{}`", item.trait_path())
            }
            TypeNamespaceItemKind::TraitAlias(item) => {
                format!("trait alias `{}`", item.trait_alias_scope_path())
            }
            TypeNamespaceItemKind::EnumVariant(item) => {
                format!(
                    "enum variant `{}::{}`",
                    item.path().enum_scope,
                    item.path().variant
                )
            }
            TypeNamespaceItemKind::ExternCrate(target) => {
                format!("extern crate `{}`", target.display())
            }
            TypeNamespaceItemKind::TypeAlias(item) => item.description_for_error(),
        }
    }

    /// Generics declared by this item, for items that declare any.
    pub fn syn_generics(&self) -> Option<syn::Generics> {
        match self {
            TypeNamespaceItemKind::Struct(item) => Some(item.syn_generics().clone()),
            TypeNamespaceItemKind::Enum(item) => Some(item.syn_generics().clone()),
            TypeNamespaceItemKind::TypeAlias(item) => Some(item.syn_generics().clone()),
            TypeNamespaceItemKind::Union(item) => Some(item.syn_generics().clone()),
            _ => None,
        }
    }

    pub fn as_trait(&self) -> Option<&TraitItem> {
        if let Self::Trait(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_struct(&self) -> Option<&StructItem> {
        if let Self::Struct(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_enum(&self) -> Option<&EnumItem> {
        if let Self::Enum(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_union(&self) -> Option<&UnionItem> {
        if let Self::Union(v) = self {
            Some(v)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValueNamespaceItem {
    pub kind: ValueNamespaceItemKind,
    pub visibility: Visibility,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ValueNamespaceItemKind {
    Function(FunctionItem),
    /// Unit or function-like struct (`struct A`).
    Struct(StructValueItem),
    /// Unit or function-like variant (`enum X { A, B }`).
    Variant(EnumVariantValueItem),
    /// `const` binding (only outside impls and traits)
    Const(ConstItem),
    /// `static` binding
    Static(StaticItem),
}

impl ValueNamespaceItemKind {
    pub fn description_for_error(&self) -> String {
        match self {
            ValueNamespaceItemKind::Function(item) => {
                format!("function `{}`", item.fn_scope_path())
            }
            ValueNamespaceItemKind::Struct(item) => {
                format!("struct `{}`", item.struct_scope_path())
            }
            ValueNamespaceItemKind::Const(item) => {
                format!("const `{}`", item.ident())
            }
            ValueNamespaceItemKind::Static(item) => {
                format!("static `{}`", item.item().ident)
            }
            ValueNamespaceItemKind::Variant(variant) => {
                format!(
                    "enum variant `{}::{}`",
                    variant.path().enum_scope,
                    variant.path().variant
                )
            }
        }
    }

    pub fn ident(&self) -> &Ident {
        match self {
            ValueNamespaceItemKind::Function(item) => item.ident(),
            ValueNamespaceItemKind::Struct(item) => &item.item().ident,
            ValueNamespaceItemKind::Variant(item) => &item.path().variant,
            ValueNamespaceItemKind::Const(item) => item.ident(),
            ValueNamespaceItemKind::Static(item) => &item.item().ident,
        }
    }

    pub fn as_function(&self) -> Option<&FunctionItem> {
        if let Self::Function(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_function_mut(&mut self) -> Option<&mut FunctionItem> {
        if let Self::Function(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn params(&self, context: Definitions<'_>) -> Result<Parameters> {
        match self {
            ValueNamespaceItemKind::Function(item) => Ok(item
                .definition(context, ErrorLevel::Detailed)?
                .params()
                .clone()),
            ValueNamespaceItemKind::Struct(item) => Ok(item
                .definition(context, ErrorLevel::Detailed)?
                .params()
                .clone()),
            ValueNamespaceItemKind::Variant(item) => Ok(item
                .definition(context, ErrorLevel::Detailed)?
                .enum_()
                .params()
                .clone()),
            ValueNamespaceItemKind::Const(_) | ValueNamespaceItemKind::Static(_) => {
                Ok(Parameters::empty())
            }
        }
    }

    #[expect(dead_code)]
    pub fn scope_path(&self) -> Option<&ScopePath> {
        match self {
            ValueNamespaceItemKind::Function(item) => Some(item.fn_scope_path()),
            ValueNamespaceItemKind::Struct(item) => Some(item.struct_scope_path()),
            ValueNamespaceItemKind::Variant(item) => Some(&item.path().enum_scope),
            ValueNamespaceItemKind::Const(_) | ValueNamespaceItemKind::Static(_) => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Namespace<ItemType> {
    items: FastIndexMap<Ident, ItemType>,
    anonymous_items: Vec<ItemType>,
}

impl<ItemType> Default for Namespace<ItemType> {
    fn default() -> Self {
        Self {
            items: Default::default(),
            anonymous_items: Default::default(),
        }
    }
}

impl<ItemType> Namespace<ItemType> {
    pub fn new() -> Self {
        Self {
            items: FastIndexMap::default(),
            anonymous_items: Vec::new(),
        }
    }

    pub fn add(&mut self, ident: &Ident, item: impl Into<ItemType>) -> Result<()> {
        match self.items.entry(ident.clone()) {
            indexmap::map::Entry::Occupied(entry) => Err(Error::new_without_snippet(
                ErrorId::DuplicateName,
                ident,
                format!("the name `{}` is defined multiple times", ident),
                ErrorLevel::Detailed,
            )
            .with_detail(
                entry.key().span(),
                format!("previous definition of `{}` here", entry.key()),
            )
            .with_detail(ident, format!("`{}` redefined here", ident))),
            indexmap::map::Entry::Vacant(entry) => {
                entry.insert(item.into());
                Ok(())
            }
        }
    }

    pub fn add_anonymous(&mut self, item: impl Into<ItemType>) {
        let item = item.into();
        self.anonymous_items.push(item);
    }

    pub fn get(&self, ident: &Ident) -> Option<&ItemType> {
        self.items.get(ident)
    }

    pub fn get_key_value(&self, ident: &Ident) -> Option<(&Ident, &ItemType)> {
        self.items.get_key_value(ident)
    }

    pub fn get_mut(&mut self, ident: &Ident) -> Option<&mut ItemType> {
        self.items.get_mut(ident)
    }

    pub fn remove(&mut self, ident: &Ident) -> Result<()> {
        let old = self.items.swap_remove(ident);
        ensure!(
            old.is_some(),
            ErrorLevel::Detailed,
            "namespace item not found: {ident}"
        );
        Ok(())
    }

    pub fn all(&self) -> impl Iterator<Item = &ItemType> {
        self.items.values().chain(self.anonymous_items.iter())
    }
}

/// See also: [Namespaces reference](https://doc.rust-lang.org/reference/names/namespaces.html)
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, EnumIter, Hash, Serialize, Deserialize,
)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MacroNamespaceItem {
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

impl MacroNamespaceItem {
    pub fn description_for_error(&self) -> String {
        format!("macro `{}`", self.ident)
    }
}
