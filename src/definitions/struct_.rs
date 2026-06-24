use {
    crate::{
        context::InterpreterContext,
        definitions::{
            FieldsDefinitionKind, FunctionDefinition,
            function::{Constructor, FunctionImplementation},
        },
        scope_path::{ScopePath, ScopePathComponent},
        type_::{FnType, Type},
        value::{FieldsValueKind, FnValue, StructValue, ValueBox},
    },
    anyhow::Context,
    parking_lot::Mutex,
    std::{
        fmt::{Debug, Display},
        sync::Arc,
    },
    syn::Ident,
};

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
        context: &InterpreterContext,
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

    pub fn as_value(&self) -> Option<ValueBox> {
        match &self.0.fields {
            FieldsDefinitionKind::Named { .. } => None,
            FieldsDefinitionKind::Unnamed(fields) => {
                let fn_type = FnType::new(
                    fields.iter().map(|f| f.type_().clone()).collect(),
                    Type::Struct(self.type_scope()),
                );
                let definition = self.clone();
                let func = FunctionDefinition::new(
                    self.ident().clone(),
                    false,
                    FunctionImplementation::Constructor(Constructor {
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
                    self.0.parent_scope.clone(),
                );
                Some(ValueBox::new(FnValue(func)))
            }
            FieldsDefinitionKind::Unit => {
                let value = StructValue::new_validated(self.clone(), FieldsValueKind::Unit);
                Some(ValueBox::new(value))
            }
        }
    }

    pub fn type_scope(&self) -> ScopePath {
        self.0
            .parent_scope
            .join(ScopePathComponent::Type(self.0.ident.clone()))
    }
}

#[derive(Debug)]
struct StructValueItemInner {
    scope_path: ScopePath,
    item: Arc<syn::ItemStruct>,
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

    pub fn item(&self) -> &syn::ItemStruct {
        &self.0.item
    }

    pub fn scope_path(&self) -> &ScopePath {
        &self.0.scope_path
    }

    pub fn definition(&self, context: &InterpreterContext) -> anyhow::Result<StructDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = StructDefinition::parse(context, &self.0.scope_path, &self.0.item)?;
        *lock = Some(definition.clone());
        Ok(definition)
    }
}
