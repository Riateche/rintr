use {
    crate::{
        context::InterpreterContext,
        definitions::{
            FieldsDefinitionKind, FunctionDefinition,
            function::{Constructor, FunctionImplementation},
        },
        namespace::ValueNamespaceItem,
        scope_path::{ScopePath, ScopePathComponent},
        type_::{FnType, Type},
        value::{EnumValue, FieldsValueKind, ValueBox},
    },
    std::{collections::HashMap, fmt::Display, sync::Arc},
    syn::Ident,
};

#[derive(Debug)]
struct EnumDefinitionInner {
    parent_scope: ScopePath,
    ident: Ident,
    variants_by_declaration_order: Vec<EnumVariantInfo>,
    variants_by_name: HashMap<String, EnumVariantInfo>,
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
    pub fn parse(
        context: &mut InterpreterContext,
        scope_path: &ScopePath,
        item: &syn::ItemEnum,
    ) -> anyhow::Result<Self> {
        // TODO: it's more correct to use the enum's scope, but it doesn't exist during parsing.
        let variants_by_declaration_order = item
            .variants
            .iter()
            .map(|v| EnumVariantInfo::parse(context, scope_path, v))
            .collect::<anyhow::Result<Vec<EnumVariantInfo>>>()?;

        Ok(Self(Arc::new(EnumDefinitionInner {
            parent_scope: scope_path.clone(),
            ident: item.ident.clone(),
            variants_by_name: variants_by_declaration_order
                .iter()
                .map(|v| (v.ident().to_string(), v.clone()))
                .collect(),
            variants_by_declaration_order,
        })))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    #[expect(dead_code)]
    pub fn variants_by_name(&self) -> &HashMap<String, EnumVariantInfo> {
        &self.0.variants_by_name
    }

    pub fn variants_by_declaration_order(&self) -> &[EnumVariantInfo] {
        &self.0.variants_by_declaration_order
    }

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

#[derive(Debug)]
pub struct EnumVariantInfoInner {
    parent_scope: ScopePath,
    ident: Ident,
    fields: FieldsDefinitionKind,
}

#[derive(Debug, Clone)]
pub struct EnumVariantInfo(Arc<EnumVariantInfoInner>);

impl PartialEq for EnumVariantInfo {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for EnumVariantInfo {}
impl std::hash::Hash for EnumVariantInfo {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl EnumVariantInfo {
    pub fn parse(
        context: &mut InterpreterContext,
        scope_path: &ScopePath,
        item: &syn::Variant,
    ) -> anyhow::Result<Self> {
        Ok(Self(Arc::new(EnumVariantInfoInner {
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
}

#[derive(Debug, Clone)]
pub struct EnumVariantDefinition(Arc<EnumVariantInfoInner>);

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
        Ok(Self(Arc::new(EnumVariantInfoInner {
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

    pub fn as_value_namespace_item(&self) -> Option<ValueNamespaceItem> {
        match self.fields() {
            FieldsDefinitionKind::Named { .. } => None,
            FieldsDefinitionKind::Unnamed(fields) => {
                let fn_type = FnType::new(
                    fields.iter().map(|f| f.type_().clone()).collect(),
                    Type::Enum(self.0.parent_scope.clone()),
                );
                let variant_definition = self.clone();
                let function = FunctionDefinition::new(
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
                Some(ValueNamespaceItem::Function(function))
            }
            FieldsDefinitionKind::Unit => Some(ValueNamespaceItem::UnitVariant(self.clone())),
        }
    }

    pub fn create_unit_value(&self) -> Option<EnumValue> {
        if let &FieldsDefinitionKind::Unit = self.fields() {
            Some(EnumValue::new_validated(
                self.clone(),
                FieldsValueKind::Unit,
            ))
        } else {
            None
        }
    }
}
