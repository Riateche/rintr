//! `struct` types.

use {
    crate::{
        context::InterpreterContext,
        definitions::{
            FieldsDefinitionKind, FunctionDefinition, GenericTypeParameter, bounds::Bounds,
            function::FunctionImplementation,
        },
        scope_path::ScopePath,
        type_::{FnType, StructType, Type, TypeHint},
        value::{FieldsValueKind, FnValue, StructValue, ValueBox},
    },
    parking_lot::Mutex,
    serde::{Deserialize, Serialize},
    std::{
        fmt::{Debug, Display},
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(Debug, Serialize, Deserialize)]
struct StructItemInner {
    struct_scope_path: ScopePath,
    generics: Vec<GenericTypeParameter>,
    #[serde(with = "serde_rc")]
    item: Arc<syn::ItemStruct>,
    #[serde(with = "serde_rc")]
    definition: Arc<Mutex<Option<StructDefinition>>>,
}

/// Type namespace item corresponding to a `struct`.
///
/// `StructItem` is created and registered during scope initialization phase.
/// It can be used later at execution stage to obtain a `StructDefinition`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructItem(#[serde(with = "serde_rc")] Arc<StructItemInner>);

impl PartialEq for StructItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for StructItem {}
impl Hash for StructItem {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl StructItem {
    pub fn new(
        struct_scope_path: ScopePath,
        generics: Vec<GenericTypeParameter>,
        item: Arc<syn::ItemStruct>,
        definition: Arc<Mutex<Option<StructDefinition>>>,
    ) -> Self {
        Self(Arc::new(StructItemInner {
            struct_scope_path,
            generics,
            item,
            definition,
        }))
    }

    pub fn struct_scope_path(&self) -> &ScopePath {
        &self.0.struct_scope_path
    }

    pub fn generics(&self) -> &[GenericTypeParameter] {
        &self.0.generics
    }

    #[expect(dead_code)]
    pub fn item(&self) -> &Arc<syn::ItemStruct> {
        &self.0.item
    }

    pub fn definition(&self, context: &InterpreterContext) -> anyhow::Result<StructDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = StructDefinition::parse(
            context,
            &self.0.struct_scope_path,
            &self.0.item,
            self.0.generics.clone(),
        )?;
        *lock = Some(definition.clone());
        Ok(definition)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StructDefinitionInner {
    struct_scope_path: ScopePath,
    ident: Ident,
    fields: FieldsDefinitionKind,
    generics: Vec<GenericTypeParameter>,
    bounds: Bounds,
}

const _: () = const {
    const fn assert_send<T: Send>() {}

    assert_send::<StructDefinition>();
};

/// `struct` item with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructDefinition(#[serde(with = "serde_rc")] Arc<StructDefinitionInner>);

impl Display for StructDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "struct {}", self.0.ident)
    }
}

impl PartialEq for StructDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for StructDefinition {}
impl Hash for StructDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl StructDefinition {
    pub fn parse(
        context: &InterpreterContext,
        struct_scope_path: &ScopePath,
        item: &syn::ItemStruct,
        generics: Vec<GenericTypeParameter>,
    ) -> anyhow::Result<Self> {
        Ok(Self(Arc::new(StructDefinitionInner {
            struct_scope_path: struct_scope_path.clone(),
            ident: item.ident.clone(),
            fields: FieldsDefinitionKind::parse(context, struct_scope_path, &item.fields)?,
            generics,
            bounds: Bounds::parse(context, struct_scope_path, &item.generics)?,
        })))
    }

    pub fn fields(&self) -> &FieldsDefinitionKind {
        &self.0.fields
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn generics(&self) -> &[GenericTypeParameter] {
        &self.0.generics
    }

    pub fn as_type(&self) -> StructType {
        StructType::new(
            self.0.struct_scope_path.clone(),
            self.0
                .generics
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
                    Type::Struct(StructType::new(
                        self.type_scope().clone(),
                        self.0
                            .generics
                            .iter()
                            .cloned()
                            .map(Type::GenericParameter)
                            .collect(),
                    )),
                );
                let definition = self.clone();
                let func = FunctionDefinition::new(
                    self.ident().clone(),
                    self.0.generics.clone(),
                    self.0.bounds.clone(),
                    false,
                    FunctionImplementation::StructConstructor {
                        struct_: definition.clone(),
                        generics: self
                            .0
                            .generics
                            .iter()
                            .cloned()
                            .map(Type::GenericParameter)
                            .collect(),
                    },
                    fn_type,
                    self.0.struct_scope_path.clone(),
                );
                Some(ValueBox::new(FnValue(func)))
            }
            FieldsDefinitionKind::Unit => {
                let mut generics = None;
                if !self.0.generics.is_empty() {
                    match type_hint {
                        TypeHint::Exact(expected_type) | TypeHint::Likely(expected_type) => {
                            if let Type::Struct(expected_type) = expected_type {
                                if expected_type.struct_scope_path() == &self.0.struct_scope_path
                                    && expected_type.generics().len() == self.0.generics.len()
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
                        .generics
                        .iter()
                        .cloned()
                        .map(Type::GenericParameter)
                        .collect()
                });
                let value =
                    StructValue::new_validated(self.clone(), generics, FieldsValueKind::Unit);
                Some(ValueBox::new(value))
            }
        }
    }

    pub fn type_scope(&self) -> &ScopePath {
        &self.0.struct_scope_path
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StructValueItemInner {
    struct_scope_path: ScopePath,
    #[serde(with = "serde_rc")]
    item: Arc<syn::ItemStruct>,
    #[serde(with = "serde_rc")]
    definition: Arc<Mutex<Option<StructDefinition>>>,
    generics: Vec<GenericTypeParameter>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructValueItem(#[serde(with = "serde_rc")] Arc<StructValueItemInner>);

impl PartialEq for StructValueItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl StructValueItem {
    pub fn new(
        struct_scope_path: ScopePath,
        item: Arc<syn::ItemStruct>,
        definition: Arc<Mutex<Option<StructDefinition>>>,
        generics: Vec<GenericTypeParameter>,
    ) -> Self {
        Self(Arc::new(StructValueItemInner {
            struct_scope_path,
            item,
            definition,
            generics,
        }))
    }

    pub fn item(&self) -> &syn::ItemStruct {
        &self.0.item
    }

    pub fn struct_scope_path(&self) -> &ScopePath {
        &self.0.struct_scope_path
    }

    pub fn definition(&self, context: &InterpreterContext) -> anyhow::Result<StructDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = StructDefinition::parse(
            context,
            &self.0.struct_scope_path,
            &self.0.item,
            self.0.generics.clone(),
        )?;
        *lock = Some(definition.clone());
        Ok(definition)
    }
}
