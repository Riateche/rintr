//! `struct` types.

use {
    crate::{
        binding::{BindingFrameKind, BindingFrames},
        context::InterpreterContext,
        definitions::{
            FieldsDefinitionKind, FunctionDefinition, TypeParameter, TypeParameters,
            bounds::Bounds, function::FunctionImplementation,
        },
        error::{Context, ErrorLevel, Result},
        scope_path::ScopePath,
        type_::{FnType, StructType, Type, TypeHint},
        value::{FieldsValueKind, FnValue, StructValue, ValueBox},
    },
    indexmap::IndexMap,
    parking_lot::Mutex,
    proc_macro2::Span,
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
    generics: Vec<TypeParameter>,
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
        generics: Vec<TypeParameter>,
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

    pub fn generics(&self) -> &[TypeParameter] {
        &self.0.generics
    }

    pub fn definition(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> Result<StructDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = StructDefinition::parse(
            context,
            &self.0.struct_scope_path,
            &self.0.item,
            self.0.generics.clone(),
            error_level,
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
    type_params: TypeParameters,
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
        type_parameters: Vec<TypeParameter>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let bounds = Bounds::parse(context, struct_scope_path, &item.generics, error_level)?;
        context
            .scopes
            .get(&struct_scope_path)?
            .set_bounds(bounds.clone());
        let mut binding_frames = BindingFrames::new();
        let frame =
            binding_frames.push_frame(BindingFrameKind::Declaration, struct_scope_path.clone());
        frame.add_bounds(&bounds);

        let fields = FieldsDefinitionKind::parse(
            context,
            struct_scope_path,
            &item.fields,
            &binding_frames,
            error_level,
        )?;

        binding_frames.pop_frame()?;
        binding_frames.close()?;
        Ok(Self(Arc::new(StructDefinitionInner {
            struct_scope_path: struct_scope_path.clone(),
            ident: item.ident.clone(),
            fields,
            type_params: TypeParameters::new(type_parameters, bounds),
        })))
    }

    pub fn fields(&self) -> &FieldsDefinitionKind {
        &self.0.fields
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn type_params(&self) -> &TypeParameters {
        &self.0.type_params
    }

    pub fn as_type(&self) -> StructType {
        StructType::new(
            self.0.struct_scope_path.clone(),
            self.0.type_params.values().to_vec(),
        )
    }

    pub fn as_function(&self) -> Option<FunctionDefinition> {
        let FieldsDefinitionKind::Unnamed(fields) = &self.0.fields else {
            return None;
        };
        let fn_type = FnType::new(
            fields.iter().map(|f| f.type_().clone()).collect(),
            Type::Struct(StructType::new(
                self.type_scope().clone(),
                self.0.type_params.values().to_vec(),
            )),
        );
        let params = self.0.type_params.clone();
        Some(FunctionDefinition::new_from_struct_or_variant(
            self.ident().clone(),
            params.clone(),
            false,
            FunctionImplementation::StructConstructor(self.clone()),
            fn_type,
            self.0.struct_scope_path.clone(),
        ))
    }

    pub fn as_value(
        &self,
        context: &InterpreterContext,
        span: &Span,
        type_hint: &TypeHint,
        error_level: ErrorLevel,
    ) -> Result<Option<ValueBox>> {
        match &self.0.fields {
            FieldsDefinitionKind::Named { .. } => Ok(None),
            FieldsDefinitionKind::Unnamed(_) => {
                let func = self
                    .as_function()
                    .context(error_level, "expected function")?;
                Ok(Some(ValueBox::new(FnValue(func))))
            }
            FieldsDefinitionKind::Unit => {
                // TODO: move this logic somewhere else?
                let mut generics = None;
                if !self.0.type_params.params().is_empty() {
                    match type_hint {
                        TypeHint::Exact(expected_type) | TypeHint::Likely(expected_type) => {
                            if let Type::Struct(expected_type) = expected_type {
                                if expected_type.struct_scope_path() == &self.0.struct_scope_path
                                    && expected_type.generics().len()
                                        == self.0.type_params.params().len()
                                {
                                    generics = Some(expected_type.generics().to_vec());
                                }
                            }
                        }
                        TypeHint::Infer => {}
                    }
                }
                let generics = generics.unwrap_or_else(|| self.0.type_params.values().to_vec());
                let mapping = self.0.type_params.create_mapping(&generics)?;
                let new_definition =
                    self.substitute_params(context, span, &mapping, error_level)?;
                let value = StructValue::new_validated(new_definition, FieldsValueKind::Unit);
                Ok(Some(ValueBox::new(value)))
            }
        }
    }

    pub fn type_scope(&self) -> &ScopePath {
        &self.0.struct_scope_path
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self(Arc::new(StructDefinitionInner {
            type_params: self.0.type_params.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?,
            struct_scope_path: self.0.struct_scope_path.clone(),
            ident: self.0.ident.clone(),
            fields: self
                .0
                .fields
                .substitute_params(context, span, mapping, error_level)?,
        })))
    }

    pub fn description_for_error(&self) -> String {
        self.as_type().description_for_error()
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StructValueItemInner {
    struct_scope_path: ScopePath,
    #[serde(with = "serde_rc")]
    item: Arc<syn::ItemStruct>,
    #[serde(with = "serde_rc")]
    definition: Arc<Mutex<Option<StructDefinition>>>,
    generics: Vec<TypeParameter>,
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
        generics: Vec<TypeParameter>,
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

    pub fn definition(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> Result<StructDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = StructDefinition::parse(
            context,
            &self.0.struct_scope_path,
            &self.0.item,
            self.0.generics.clone(),
            error_level,
        )?;
        *lock = Some(definition.clone());
        Ok(definition)
    }
}
