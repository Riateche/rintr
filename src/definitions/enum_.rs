use {
    crate::{
        context::InterpreterContext,
        definitions::{
            FieldsDefinitionKind, FunctionDefinition,
            function::{Constructor, FunctionImplementation},
        },
        name_resolver::EnumVariantPath,
        scope_path::{ScopePath, ScopePathComponent},
        type_::{FnType, Type},
        value::{EnumValue, FieldsValueKind, FnValue, ValueBox},
    },
    itertools::Itertools,
    parking_lot::Mutex,
    std::{collections::HashMap, fmt::Display, sync::Arc},
    syn::Ident,
};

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

#[derive(Debug)]
struct EnumDefinitionInner {
    parent_scope: ScopePath,
    ident: Ident,
    variants_by_declaration_order: Vec<Ident>,
    variants_by_name: HashMap<String, Ident>,
}

#[derive(Debug, Clone)]
pub struct EnumDefinition(Arc<EnumDefinitionInner>);

impl PartialEq for EnumDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for EnumDefinition {}
impl std::hash::Hash for EnumDefinition {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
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

#[derive(Debug)]
pub struct EnumVariantDefinitionInner {
    parent_scope: ScopePath,
    ident: Ident,
    fields: FieldsDefinitionKind,
}

#[derive(Debug, Clone)]
pub struct EnumVariantDefinition(Arc<EnumVariantDefinitionInner>);

impl PartialEq for EnumVariantDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for EnumVariantDefinition {}
impl std::hash::Hash for EnumVariantDefinition {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl EnumVariantDefinition {
    pub fn parse(
        context: &InterpreterContext,
        scope_path: &ScopePath,
        item: &syn::Variant,
    ) -> anyhow::Result<Self> {
        Ok(Self(Arc::new(EnumVariantDefinitionInner {
            parent_scope: scope_path.clone(),
            ident: item.ident.clone(),
            fields: FieldsDefinitionKind::parse(context, scope_path, &item.fields)?,
        })))
    }

    pub fn fields(&self) -> &FieldsDefinitionKind {
        &self.0.fields
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn parent_scope(&self) -> &ScopePath {
        &self.0.parent_scope
    }

    pub fn as_value(&self) -> Option<ValueBox> {
        match &self.0.fields {
            FieldsDefinitionKind::Named { .. } => None,
            FieldsDefinitionKind::Unnamed(fields) => {
                let fn_type = FnType::new(
                    fields.iter().map(|f| f.type_().clone()).collect(),
                    Type::Enum(self.0.parent_scope.clone()),
                );
                let variant_definition = self.clone();
                let func = FunctionDefinition::new(
                    self.ident().clone(),
                    false,
                    FunctionImplementation::Constructor(Constructor {
                        ident: self.ident().clone(),
                        function: Arc::new(move |args| {
                            let fields = args.into_iter().map(|(_span, value)| value).collect();
                            let value = EnumValue::new_validated(
                                variant_definition.clone(),
                                FieldsValueKind::Unnamed(fields),
                            );
                            ValueBox::new(value)
                        }),
                    }),
                    fn_type,
                    self.parent_scope().clone(),
                );
                Some(ValueBox::new(FnValue(func)))
            }
            FieldsDefinitionKind::Unit => {
                let value = EnumValue::new_validated(self.clone(), FieldsValueKind::Unit);
                Some(ValueBox::new(value))
            }
        }
    }
}

#[derive(Debug)]
struct VariantValueItemInner {
    path: EnumVariantPath,
    item: Arc<syn::Variant>,
    definition: Arc<Mutex<Option<EnumVariantDefinition>>>,
}

#[derive(Debug, Clone)]
pub struct EnumVariantValueItem(Arc<VariantValueItemInner>);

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

    pub fn definition(
        &self,
        context: &InterpreterContext,
    ) -> anyhow::Result<EnumVariantDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition =
            EnumVariantDefinition::parse(context, &self.0.path.enum_scope, &self.0.item)?;
        *lock = Some(definition.clone());
        Ok(definition)
    }
}
