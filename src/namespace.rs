use {
    crate::{
        PackageId,
        context::InterpreterContext,
        definitions::{
            ConstDefinition, EnumDefinition, EnumVariantDefinition, FunctionDefinition,
            StructDefinition,
        },
        error::{Error, ErrorId},
        executor::ItemFnNoBody,
        name_resolver::EnumVariantPath,
        scope_path::ScopePath,
        trait_::TraitDefinition,
        type_::Type,
    },
    anyhow::{Context, ensure},
    derive_more::From,
    parking_lot::Mutex,
    std::{
        collections::{BTreeMap, btree_map},
        sync::Arc,
    },
    strum::EnumIter,
    syn::Ident,
};

#[derive(Debug, Clone, From)]
pub enum TypeNamespaceItem {
    Enum(EnumDefinition),
    Struct(StructDefinition),
    Trait(TraitDefinition),
    EnumVariant(EnumVariantDefinition),
}

impl TypeNamespaceItem {
    #[expect(dead_code)]
    pub fn description_for_error(&self) -> String {
        match self {
            TypeNamespaceItem::Struct(type_) => format!("{type_}"),
            TypeNamespaceItem::Enum(type_) => format!("{type_}"),
            TypeNamespaceItem::Trait(trait_) => {
                format!("trait `{}`", trait_.syn_item.ident)
            }
            TypeNamespaceItem::EnumVariant(variant) => {
                format!(
                    "enum variant `{}::{}`",
                    variant
                        .parent_scope()
                        .last()
                        .map(|i| i.to_string())
                        .unwrap_or_default(),
                    variant.ident()
                )
            }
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
pub struct EnumItem {
    pub scope_path: ScopePath,
    pub item: syn::ItemEnum,
    pub definition: Arc<Mutex<Option<EnumDefinition>>>,
}

impl PartialEq for EnumItem {
    fn eq(&self, other: &Self) -> bool {
        self.scope_path == other.scope_path
            && self.item == other.item
            && Arc::ptr_eq(&self.definition, &other.definition)
    }
}

impl EnumItem {
    pub fn new(scope_path: ScopePath, item: syn::ItemEnum) -> Self {
        Self {
            scope_path,
            item,
            definition: Arc::new(Mutex::new(None)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct StructItem {
    pub scope_path: ScopePath,
    pub item: Arc<syn::ItemStruct>,
    pub definition: Arc<Mutex<Option<StructDefinition>>>,
}

impl PartialEq for StructItem {
    fn eq(&self, other: &Self) -> bool {
        self.scope_path == other.scope_path
            && self.item == other.item
            && Arc::ptr_eq(&self.definition, &other.definition)
    }
}

impl StructItem {
    pub fn new(
        scope_path: ScopePath,
        item: Arc<syn::ItemStruct>,
        definition: Arc<Mutex<Option<StructDefinition>>>,
    ) -> Self {
        Self {
            scope_path,
            item,
            definition,
        }
    }

    pub fn definition(&self, context: &InterpreterContext) -> anyhow::Result<StructDefinition> {
        let mut lock = self.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = StructDefinition::parse(
            context,
            &self.scope_path.parent().context("invalid struct path")?,
            &self.item,
        )?;
        *lock = Some(definition.clone());
        Ok(definition)
    }
}

#[derive(Debug, Clone)]
pub struct TraitItem {
    pub scope_path: ScopePath,
    pub item: syn::ItemTrait,
    pub definition: Arc<Mutex<Option<TraitDefinition>>>,
}

impl PartialEq for TraitItem {
    fn eq(&self, other: &Self) -> bool {
        self.scope_path == other.scope_path
            && self.item == other.item
            && Arc::ptr_eq(&self.definition, &other.definition)
    }
}

impl TraitItem {
    pub fn new(scope_path: ScopePath, item: syn::ItemTrait) -> Self {
        Self {
            scope_path,
            item,
            definition: Arc::new(Mutex::new(None)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct EnumVariantItem {
    pub path: EnumVariantPath,
    pub item: Arc<syn::Variant>,
    pub definition: Arc<Mutex<Option<EnumVariantDefinition>>>,
}

impl PartialEq for EnumVariantItem {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
            && self.item == other.item
            && Arc::ptr_eq(&self.definition, &other.definition)
    }
}

impl EnumVariantItem {
    pub fn new(
        path: EnumVariantPath,
        item: Arc<syn::Variant>,
        definition: Arc<Mutex<Option<EnumVariantDefinition>>>,
    ) -> Self {
        Self {
            path,
            item,
            definition,
        }
    }

    pub fn definition(
        &self,
        context: &InterpreterContext,
    ) -> anyhow::Result<EnumVariantDefinition> {
        let mut lock = self.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = EnumVariantDefinition::parse(context, &self.path.enum_scope, &self.item)?;
        *lock = Some(definition.clone());
        Ok(definition)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeNamespaceStage1ItemKind {
    ExternCrate(PackageId),
    Module(ScopePath),
    Enum(EnumItem),
    Struct(StructItem),
    Union(ScopePath),
    PrimitiveType(Type),
    Trait(TraitItem),
    TraitAlias(ScopePath),
    TypeAlias(ScopePath),
    EnumVariant(EnumVariantItem),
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
            TypeNamespaceStage1ItemKind::Struct(item) => format!("struct `{}`", item.scope_path),
            TypeNamespaceStage1ItemKind::Union(scope_path) => format!("union `{scope_path}`"),
            TypeNamespaceStage1ItemKind::Enum(item) => format!("enum `{}`", item.scope_path),
            TypeNamespaceStage1ItemKind::PrimitiveType(type_) => {
                format!("primitive type `{type_}`")
            }
            TypeNamespaceStage1ItemKind::Trait(item) => {
                format!("trait `{}`", item.scope_path)
            }
            TypeNamespaceStage1ItemKind::TraitAlias(scope_path) => {
                format!("trait alias `{}`", scope_path)
            }
            TypeNamespaceStage1ItemKind::EnumVariant(item) => {
                format!(
                    "enum variant `{}::{}`",
                    item.path.enum_scope, item.path.variant
                )
            }
            TypeNamespaceStage1ItemKind::ExternCrate(target) => {
                format!("extern crate `{}`", target.display())
            }
            TypeNamespaceStage1ItemKind::TypeAlias(scope_path) => {
                format!("type alias {scope_path}")
            }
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

    pub fn as_enum_variant(&self) -> Option<&EnumVariantItem> {
        if let Self::EnumVariant(v) = self {
            Some(v)
        } else {
            None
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
                    variant
                        .parent_scope()
                        .last()
                        .map(|v| v.to_string())
                        .unwrap_or_default(),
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

#[derive(Debug, Clone, PartialEq, From)]
pub enum FunctionItemKind {
    Regular(syn::ItemFn),
    NoBody(ItemFnNoBody),
}

#[derive(Debug)]
struct FunctionItemInner {
    scope_path: ScopePath,
    #[expect(dead_code)]
    item: FunctionItemKind,
    #[expect(dead_code)]
    definition: Arc<Mutex<Option<FunctionDefinition>>>,
}

#[derive(Debug, Clone)]
pub struct FunctionItem(Arc<FunctionItemInner>);

impl PartialEq for FunctionItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl FunctionItem {
    pub fn new(scope_path: ScopePath, item: impl Into<FunctionItemKind>) -> Self {
        Self(Arc::new(FunctionItemInner {
            scope_path,
            item: item.into(),
            definition: Arc::new(Mutex::new(None)),
        }))
    }

    pub fn scope_path(&self) -> &ScopePath {
        &self.0.scope_path
    }
}

#[derive(Debug)]
struct StructValueItemInner {
    scope_path: ScopePath,
    #[expect(dead_code)]
    item: Arc<syn::ItemStruct>,
    #[expect(dead_code)]
    definition: Arc<Mutex<Option<StructDefinition>>>,
}

#[derive(Debug, Clone)]
pub struct StructValueItem(Arc<StructValueItemInner>);

impl PartialEq for StructValueItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl StructValueItem {
    pub fn new(
        scope_path: ScopePath,
        item: Arc<syn::ItemStruct>,
        definition: Arc<Mutex<Option<StructDefinition>>>,
    ) -> Self {
        Self(Arc::new(StructValueItemInner {
            scope_path,
            item,
            definition,
        }))
    }

    pub fn scope_path(&self) -> &ScopePath {
        &self.0.scope_path
    }
}

#[derive(Debug)]
struct VariantValueItemInner {
    path: EnumVariantPath,
    #[expect(dead_code)]
    item: Arc<syn::Variant>,
    #[expect(dead_code)]
    definition: Arc<Mutex<Option<EnumVariantDefinition>>>,
}

#[derive(Debug, Clone)]
pub struct VariantValueItem(Arc<VariantValueItemInner>);

impl PartialEq for VariantValueItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl VariantValueItem {
    pub fn new(
        path: EnumVariantPath,
        item: Arc<syn::Variant>,
        definition: Arc<Mutex<Option<EnumVariantDefinition>>>,
    ) -> Self {
        Self(Arc::new(VariantValueItemInner {
            path,
            item,
            definition,
        }))
    }

    pub fn path(&self) -> &EnumVariantPath {
        &self.0.path
    }
}

#[derive(Debug, Clone, PartialEq, From)]
pub enum ConstItemKind {
    Regular(Box<syn::ItemConst>),
    Impl(Box<syn::ImplItemConst>),
}

impl From<syn::ItemConst> for ConstItemKind {
    fn from(value: syn::ItemConst) -> Self {
        Self::Regular(Box::new(value))
    }
}

impl From<syn::ImplItemConst> for ConstItemKind {
    fn from(value: syn::ImplItemConst) -> Self {
        Self::Impl(Box::new(value))
    }
}

impl ConstItemKind {
    pub fn ident(&self) -> &Ident {
        match self {
            ConstItemKind::Regular(item) => &item.ident,
            ConstItemKind::Impl(item) => &item.ident,
        }
    }
}

#[derive(Debug)]
struct ConstItemInner {
    parent_scope_path: ScopePath,
    item: ConstItemKind,
    #[expect(dead_code)]
    definition: Arc<Mutex<Option<ConstDefinition>>>,
}

#[derive(Debug, Clone)]
pub struct ConstItem(Arc<ConstItemInner>);

impl PartialEq for ConstItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl ConstItem {
    pub fn new(parent_scope_path: ScopePath, item: impl Into<ConstItemKind>) -> Self {
        Self(Arc::new(ConstItemInner {
            parent_scope_path,
            item: item.into(),
            definition: Arc::new(Mutex::new(None)),
        }))
    }

    pub fn parent_scope_path(&self) -> &ScopePath {
        &self.0.parent_scope_path
    }

    pub fn item(&self) -> &ConstItemKind {
        &self.0.item
    }
}

#[derive(Debug)]
struct StaticItemInner {
    parent_scope_path: ScopePath,
    item: syn::ItemStatic,
    // definition and value - coming soon
}

#[derive(Debug, Clone)]
pub struct StaticItem(Arc<StaticItemInner>);

impl PartialEq for StaticItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl StaticItem {
    pub fn new(parent_scope_path: ScopePath, item: syn::ItemStatic) -> Self {
        Self(Arc::new(StaticItemInner {
            parent_scope_path,
            item,
        }))
    }

    pub fn parent_scope_path(&self) -> &ScopePath {
        &self.0.parent_scope_path
    }

    pub fn item(&self) -> &syn::ItemStatic {
        &self.0.item
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ValueNamespaceStage1ItemKind {
    Function(FunctionItem),
    /// Unit or function-like struct (`struct A`).
    Struct(StructValueItem),
    /// Unit or function-like variant (`enum X { A, B }`).
    Variant(VariantValueItem),
    /// `const` binding
    Const(ConstItem),
    /// `static` binding
    Static(StaticItem),
}

impl ValueNamespaceStage1ItemKind {
    pub fn description_for_error(&self) -> String {
        match self {
            ValueNamespaceStage1ItemKind::Function(item) => {
                format!("function `{}`", item.scope_path())
            }
            ValueNamespaceStage1ItemKind::Struct(item) => {
                format!("struct `{}`", item.scope_path())
            }
            ValueNamespaceStage1ItemKind::Const(item) => {
                format!("const `{}`", item.item().ident())
            }
            ValueNamespaceStage1ItemKind::Static(item) => {
                format!("static `{}`", item.item().ident)
            }
            ValueNamespaceStage1ItemKind::Variant(variant) => {
                format!(
                    "enum variant `{}::{}`",
                    variant.path().enum_scope,
                    variant.path().variant
                )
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
