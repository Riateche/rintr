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
        value::{FieldsValueKind, StructValue, ValueBox},
    },
    std::{
        fmt::{Debug, Display},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(Debug)]
struct StructDefinitionInner {
    parent_scope: ScopePath,
    ident: Ident,
    fields: FieldsDefinitionKind,
}

const _: () = const {
    const fn assert_send<T: Send>() {}

    assert_send::<StructDefinition>();
};

#[derive(Debug, Clone)]
pub struct StructDefinition(Arc<StructDefinitionInner>);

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
impl std::hash::Hash for StructDefinition {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl StructDefinition {
    pub fn parse(
        context: &mut InterpreterContext,
        scope_path: &ScopePath,
        item: &syn::ItemStruct,
    ) -> anyhow::Result<Self> {
        Ok(Self(Arc::new(StructDefinitionInner {
            parent_scope: scope_path.clone(),
            ident: item.ident.clone(),
            // TODO: it's more correct to use the struct's scope, but it doesn't exist during parsing.
            fields: FieldsDefinitionKind::parse(context, scope_path, &item.fields)?,
        })))
    }

    pub fn fields(&self) -> &FieldsDefinitionKind {
        &self.0.fields
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn as_value_namespace_item(&self) -> Option<ValueNamespaceItem> {
        match &self.0.fields {
            FieldsDefinitionKind::Named { .. } => None,
            FieldsDefinitionKind::Unnamed(fields) => {
                let fn_type = FnType::new(
                    fields.iter().map(|f| f.type_().clone()).collect(),
                    Type::Struct(self.type_scope()),
                );
                let definition = self.clone();
                let function = FunctionDefinition {
                    ident: self.ident().clone(),
                    is_test: false,
                    implementation: FunctionImplementation::Constructor(Constructor {
                        ident: self.ident().clone(),
                        function: Arc::new(move |args| {
                            let fields = args.into_iter().map(|(_span, value)| value).collect();
                            let value = StructValue::new_validated(
                                definition.clone(),
                                FieldsValueKind::Unnamed(fields),
                            );
                            ValueBox::new(value)
                        }),
                    }),
                    fn_type,
                    scope: self.0.parent_scope.clone(),
                };
                Some(ValueNamespaceItem::Function(Box::new(function)))
            }
            FieldsDefinitionKind::Unit => Some(ValueNamespaceItem::UnitStruct(self.clone())),
        }
    }

    pub fn create_unit_value(&self) -> Option<StructValue> {
        if let &FieldsDefinitionKind::Unit = &self.0.fields {
            Some(StructValue::new_validated(
                self.clone(),
                FieldsValueKind::Unit,
            ))
        } else {
            None
        }
    }

    pub fn type_scope(&self) -> ScopePath {
        self.0
            .parent_scope
            .join(ScopePathComponent::Type(self.0.ident.clone()))
    }
}
