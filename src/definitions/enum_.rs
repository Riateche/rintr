//! `enum` types.
use {
    crate::{
        context::InterpreterContext,
        definitions::{
            FieldsDefinitionKind, FunctionDefinition, GenericTypeParameter, bounds::Bounds,
            function::FunctionImplementation,
        },
        scope_path::{EnumVariantPath, ScopePath, ScopePathComponent},
        type_::{EnumType, FnType, Type, TypeHint},
        value::{EnumValue, FieldsValueKind, FnValue, ValueBox},
    },
    itertools::Itertools,
    parking_lot::Mutex,
    serde::{Deserialize, Serialize},
    std::{
        collections::HashMap,
        fmt::Display,
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(Debug, Serialize, Deserialize)]
struct EnumItemInner {
    enum_scope_path: ScopePath,
    item: syn::ItemEnum,
    generics: Vec<GenericTypeParameter>,
    #[serde(with = "serde_rc")]
    definition: Arc<Mutex<Option<EnumDefinition>>>,
}

/// Type namespace item corresponding to an `enum`.
///
/// `EnumItem` is created and registered during scope initialization phase.
/// It can be used later at execution stage to obtain an `EnumDefinition`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumItem(#[serde(with = "serde_rc")] Arc<EnumItemInner>);

impl PartialEq for EnumItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for EnumItem {}
impl Hash for EnumItem {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl EnumItem {
    pub fn new(
        enum_scope_path: ScopePath,
        generics: Vec<GenericTypeParameter>,
        item: syn::ItemEnum,
    ) -> Self {
        Self(Arc::new(EnumItemInner {
            enum_scope_path,
            item,
            generics,
            definition: Arc::new(Mutex::new(None)),
        }))
    }

    pub fn enum_scope_path(&self) -> &ScopePath {
        &self.0.enum_scope_path
    }

    #[expect(dead_code)]
    pub fn item(&self) -> &syn::ItemEnum {
        &self.0.item
    }

    pub fn generics(&self) -> &[GenericTypeParameter] {
        &self.0.generics
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct EnumDefinitionInner {
    parent_scope: ScopePath,
    ident: Ident,
    variants_by_declaration_order: Vec<Ident>,
    variants_by_name: HashMap<String, Ident>,
}

/// `enum` item with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumDefinition(#[serde(with = "serde_rc")] Arc<EnumDefinitionInner>);

impl PartialEq for EnumDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for EnumDefinition {}
impl Hash for EnumDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl EnumDefinition {
    #[expect(dead_code)]
    pub fn parse(scope_path: &ScopePath, item: &syn::ItemEnum) -> anyhow::Result<Self> {
        // TODO: it's more correct to use the enum's scope, but it doesn't exist during parsing.
        let variants_by_declaration_order =
            item.variants.iter().map(|v| v.ident.clone()).collect_vec();

        Ok(Self(Arc::new(EnumDefinitionInner {
            parent_scope: scope_path.clone(),
            ident: item.ident.clone(),
            variants_by_name: variants_by_declaration_order
                .iter()
                .map(|v| (v.to_string(), v.clone()))
                .collect(),
            variants_by_declaration_order,
        })))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    #[expect(dead_code)]
    pub fn variants_by_name(&self) -> &HashMap<String, Ident> {
        &self.0.variants_by_name
    }

    #[expect(dead_code)]
    pub fn variants_by_declaration_order(&self) -> &[Ident] {
        &self.0.variants_by_declaration_order
    }

    #[expect(dead_code)]
    pub fn type_scope(&self) -> ScopePath {
        self.0
            .parent_scope
            .join(ScopePathComponent::Type(self.0.ident.clone()))
    }
}

impl Display for EnumDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "enum `{}`", self.ident())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumVariantItem {
    pub path: EnumVariantPath,
    #[serde(with = "serde_rc")]
    pub item: Arc<syn::Variant>,
    pub enum_generics: Vec<GenericTypeParameter>,
    #[serde(with = "serde_rc")]
    pub enum_syn_generics: Arc<syn::Generics>,
    #[serde(with = "serde_rc")]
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
        enum_generics: Vec<GenericTypeParameter>,
        enum_syn_generics: Arc<syn::Generics>,
    ) -> Self {
        Self {
            path,
            item,
            definition,
            enum_generics,
            enum_syn_generics,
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
        let definition = EnumVariantDefinition::parse(
            context,
            &self.path.enum_scope,
            &self.item,
            self.enum_generics.clone(),
            &self.enum_syn_generics,
        )?;
        *lock = Some(definition.clone());
        Ok(definition)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct EnumVariantDefinitionInner {
    enum_scope_path: ScopePath,
    ident: Ident,
    enum_generics: Vec<GenericTypeParameter>,
    enum_bounds: Bounds,
    fields: FieldsDefinitionKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumVariantDefinition(#[serde(with = "serde_rc")] Arc<EnumVariantDefinitionInner>);

impl PartialEq for EnumVariantDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for EnumVariantDefinition {}
impl Hash for EnumVariantDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl EnumVariantDefinition {
    pub fn parse(
        context: &InterpreterContext,
        enum_scope_path: &ScopePath,
        item: &syn::Variant,
        enum_generics: Vec<GenericTypeParameter>,
        enum_syn_generics: &syn::Generics,
    ) -> anyhow::Result<Self> {
        let enum_bounds = Bounds::parse(context, enum_scope_path, enum_syn_generics)?;
        Ok(Self(Arc::new(EnumVariantDefinitionInner {
            enum_scope_path: enum_scope_path.clone(),
            ident: item.ident.clone(),
            enum_generics,
            enum_bounds,
            fields: FieldsDefinitionKind::parse(context, enum_scope_path, &item.fields)?,
        })))
    }

    pub fn fields(&self) -> &FieldsDefinitionKind {
        &self.0.fields
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn enum_scope_path(&self) -> &ScopePath {
        &self.0.enum_scope_path
    }

    pub fn enum_generics(&self) -> &[GenericTypeParameter] {
        &self.0.enum_generics
    }

    pub fn as_type(&self) -> EnumType {
        EnumType::new(
            self.0.enum_scope_path.clone(),
            self.0
                .enum_generics
                .iter()
                .cloned()
                .map(Type::GenericParameter)
                .collect(),
        )
    }

    pub fn as_value(&self, type_hint: &TypeHint) -> Option<ValueBox> {
        match &self.0.fields {
            FieldsDefinitionKind::Named { .. } => None,
            FieldsDefinitionKind::Unnamed(fields) => {
                let fn_type = FnType::new(
                    fields.iter().map(|f| f.type_().clone()).collect(),
                    Type::Enum(EnumType::new(
                        self.0.enum_scope_path.clone(),
                        self.0
                            .enum_generics
                            .iter()
                            .cloned()
                            .map(Type::GenericParameter)
                            .collect(),
                    )),
                );
                let variant_definition = self.clone();
                let func = FunctionDefinition::new(
                    self.ident().clone(),
                    self.0.enum_generics.clone(),
                    self.0.enum_bounds.clone(),
                    false,
                    FunctionImplementation::VariantConstructor {
                        variant: variant_definition.clone(),
                        generics: self
                            .0
                            .enum_generics
                            .iter()
                            .cloned()
                            .map(Type::GenericParameter)
                            .collect(),
                    },
                    fn_type,
                    self.enum_scope_path().clone(),
                );
                Some(ValueBox::new(FnValue(func)))
            }
            FieldsDefinitionKind::Unit => {
                let mut generics = None;
                if !self.0.enum_generics.is_empty() {
                    match type_hint {
                        TypeHint::Exact(expected_type) | TypeHint::Likely(expected_type) => {
                            if let Type::Enum(expected_type) = expected_type {
                                if expected_type.enum_scope_path() == &self.0.enum_scope_path
                                    && expected_type.generics().len() == self.0.enum_generics.len()
                                {
                                    generics = Some(expected_type.generics().to_vec());
                                }
                            }
                        }
                        TypeHint::Infer => {}
                    }
                }
                let generics = generics.unwrap_or_else(|| {
                    self.0
                        .enum_generics
                        .iter()
                        .cloned()
                        .map(Type::GenericParameter)
                        .collect()
                });
                let value = EnumValue::new_validated(self.clone(), generics, FieldsValueKind::Unit);
                Some(ValueBox::new(value))
            }
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct VariantValueItemInner {
    path: EnumVariantPath,
    #[serde(with = "serde_rc")]
    item: Arc<syn::Variant>,
    enum_generics: Vec<GenericTypeParameter>,
    #[serde(with = "serde_rc")]
    enum_syn_generics: Arc<syn::Generics>,
    #[serde(with = "serde_rc")]
    definition: Arc<Mutex<Option<EnumVariantDefinition>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumVariantValueItem(#[serde(with = "serde_rc")] Arc<VariantValueItemInner>);

impl PartialEq for EnumVariantValueItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl EnumVariantValueItem {
    pub fn new(
        path: EnumVariantPath,
        item: Arc<syn::Variant>,
        definition: Arc<Mutex<Option<EnumVariantDefinition>>>,
        enum_generics: Vec<GenericTypeParameter>,
        enum_syn_generics: Arc<syn::Generics>,
    ) -> Self {
        Self(Arc::new(VariantValueItemInner {
            path,
            item,
            definition,
            enum_generics,
            enum_syn_generics,
        }))
    }

    pub fn path(&self) -> &EnumVariantPath {
        &self.0.path
    }

    pub fn definition(
        &self,
        context: &InterpreterContext,
    ) -> anyhow::Result<EnumVariantDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = EnumVariantDefinition::parse(
            context,
            &self.0.path.enum_scope,
            &self.0.item,
            self.0.enum_generics.clone(),
            &self.0.enum_syn_generics,
        )?;
        *lock = Some(definition.clone());
        Ok(definition)
    }
}
