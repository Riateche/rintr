//! `struct` types.

use {
    crate::{
        context::Definitions,
        definitions::{
            FieldsDefinitionKind, FunctionDefinition, TypeParameter, TypeParameters, bounds::Bounds,
        },
        error::{Error, ErrorId, ErrorLevel, Result},
        scope_path::ScopePath,
        type_::{FnType, StructType, Type},
    },
    indexmap::IndexMap,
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
    ) -> Self {
        Self(Arc::new(StructItemInner {
            struct_scope_path,
            generics,
            item,
        }))
    }

    pub fn struct_scope_path(&self) -> &ScopePath {
        &self.0.struct_scope_path
    }

    pub fn type_params(&self) -> &[TypeParameter] {
        &self.0.generics
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<StructDefinition> {
        // `StructItem` and `StructValueItem` describe the same struct and key the same
        // cache entry, so a unit struct is parsed once whichever namespace reaches it first.
        let path = &self.0.struct_scope_path;
        context
            .scopes
            .package(path.package_id())?
            .definitions()
            .structs
            .get_or_parse(
                path,
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        &self.0.item.ident,
                        format!("cannot resolve struct `{path}` because it depends on itself"),
                        "cyclic definition",
                        error_level,
                    )
                },
                || {
                    StructDefinition::parse(
                        context,
                        path,
                        &self.0.item,
                        self.0.generics.clone(),
                        error_level,
                    )
                },
            )
    }

    pub fn description_for_error(&self) -> String {
        format!("struct `{}`", self.0.item.ident)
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
        context: Definitions<'_>,
        struct_scope_path: &ScopePath,
        item: &syn::ItemStruct,
        type_parameters: Vec<TypeParameter>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let bounds = Bounds::parse(context, struct_scope_path, &item.generics, error_level)?;
        context
            .scopes
            .get(struct_scope_path)?
            .set_bounds(bounds.clone());
        let fields =
            FieldsDefinitionKind::parse(context, struct_scope_path, &item.fields, error_level)?;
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

    pub fn is_value(&self) -> bool {
        matches!(
            self.fields(),
            FieldsDefinitionKind::Unit | FieldsDefinitionKind::Unnamed(_)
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
            self.clone().into(),
            fn_type,
            self.0.struct_scope_path.clone(),
        ))
    }

    pub fn type_scope(&self) -> &ScopePath {
        &self.0.struct_scope_path
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self(Arc::new(StructDefinitionInner {
            type_params: self.0.type_params.substitute_params(
                context,
                span,
                mapping,
                None,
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

    pub fn field_offset(&self, field: &syn::Member, context: Definitions<'_>) -> Result<usize> {
        self.fields().field_offset(field, context)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StructValueItemInner {
    struct_scope_path: ScopePath,
    #[serde(with = "serde_rc")]
    item: Arc<syn::ItemStruct>,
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
        generics: Vec<TypeParameter>,
    ) -> Self {
        Self(Arc::new(StructValueItemInner {
            struct_scope_path,
            item,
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
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<StructDefinition> {
        // `StructItem` and `StructValueItem` describe the same struct and key the same
        // cache entry, so a unit struct is parsed once whichever namespace reaches it first.
        let path = &self.0.struct_scope_path;
        context
            .scopes
            .package(path.package_id())?
            .definitions()
            .structs
            .get_or_parse(
                path,
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        &self.0.item.ident,
                        format!("cannot resolve struct `{path}` because it depends on itself"),
                        "cyclic definition",
                        error_level,
                    )
                },
                || {
                    StructDefinition::parse(
                        context,
                        path,
                        &self.0.item,
                        self.0.generics.clone(),
                        error_level,
                    )
                },
            )
    }
}
