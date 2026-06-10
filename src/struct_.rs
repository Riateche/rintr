#![expect(dead_code)]

use {
    crate::{
        context::InterpreterContext,
        definitions::{
            FunctionDefinition,
            function::{Constructor, FunctionImplementation},
        },
        executor::syn_type_to_type,
        scope::{ScopePath, ValueNamespaceItem},
        type_::{FnType, Type},
        value::{Value, ValueBox},
    },
    itertools::Itertools,
    proc_macro2::Span,
    std::{
        collections::HashMap,
        fmt::{Debug, Display, Formatter},
        sync::Arc,
    },
    syn::{Ident, spanned::Spanned},
    tracing::warn,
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
                    fields.iter().map(|f| f.type_.clone()).collect(),
                    Type::Struct(self.clone()),
                );
                let definition = self.clone();
                let function = FunctionDefinition {
                    ident: self.ident().clone(),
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
}

#[derive(Debug, Clone)]
pub enum FieldsDefinitionKind {
    Named {
        by_declaration_order: Vec<FieldDefinition>,
        by_name: HashMap<String, FieldDefinition>,
    },
    Unnamed(Vec<FieldDefinition>),
    Unit,
}

impl FieldsDefinitionKind {
    pub fn parse(
        context: &mut InterpreterContext,
        scope_path: &ScopePath,
        item: &syn::Fields,
    ) -> anyhow::Result<Self> {
        match item {
            syn::Fields::Named(fields) => {
                let by_declaration_order = fields
                    .named
                    .iter()
                    .map(|f| FieldDefinition::parse(context, scope_path, f))
                    .collect::<anyhow::Result<Vec<_>>>()?
                    .into_iter()
                    .collect_vec();

                let by_name = by_declaration_order
                    .iter()
                    .map(|f| (f.ident.as_ref().unwrap().to_string(), f.clone()))
                    .collect();
                Ok(Self::Named {
                    by_declaration_order,
                    by_name,
                })
            }
            syn::Fields::Unnamed(fields) => Ok(Self::Unnamed(
                fields
                    .unnamed
                    .iter()
                    .map(|f| FieldDefinition::parse(context, scope_path, f))
                    .collect::<anyhow::Result<Vec<_>>>()?,
            )),
            syn::Fields::Unit => Ok(Self::Unit),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FieldDefinition {
    ident: Option<Ident>,
    type_: Type,
    span: Span,
}

impl FieldDefinition {
    pub fn parse(
        context: &mut InterpreterContext,
        scope_path: &ScopePath,
        item: &syn::Field,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            span: item.span(),
            ident: item.ident.clone(),
            type_: syn_type_to_type(context, scope_path, &item.ty)?,
        })
    }

    pub fn type_(&self) -> &Type {
        &self.type_
    }

    pub fn ident(&self) -> Option<&Ident> {
        self.ident.as_ref()
    }
}

#[derive(Debug)]
pub struct StructValue {
    type_: StructDefinition,
    fields: FieldsValueKind,
}

#[derive(Debug)]
pub enum FieldsValueKind {
    Named(HashMap<String, ValueBox>),
    Unnamed(Vec<ValueBox>),
    Unit,
}

impl StructValue {
    // `fields` must be pre-validated.
    pub fn new_validated(type_: StructDefinition, fields: FieldsValueKind) -> Self {
        Self { type_, fields }
    }
}

impl Value for StructValue {
    fn type_(&self) -> Type {
        Type::Struct(self.type_.clone())
    }

    fn display(&self) -> String {
        format!("{}", DisplayFormatter(self))
    }
}

struct DisplayFormatter<'a>(&'a StructValue);

impl Display for DisplayFormatter<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match &self.0.fields {
            FieldsValueKind::Named(fields) => {
                let FieldsDefinitionKind::Named {
                    by_declaration_order,
                    ..
                } = self.0.type_.fields()
                else {
                    warn!(value = ?self.0, "fields kind mismatch");
                    return write!(f, "<error>");
                };
                let mut debug_struct = f.debug_struct(&self.0.type_.ident().to_string());
                for field_declaration in by_declaration_order {
                    let Some(ident) = &field_declaration.ident else {
                        warn!(value = ?self.0, "missing field name in named fields");
                        return write!(f, "<error>");
                    };
                    let Some(value) = fields.get(&ident.to_string()) else {
                        warn!(value = ?self.0, "missing field");
                        return write!(f, "<error>");
                    };
                    debug_struct.field(&ident.to_string(), &DebugFieldFormatter(value));
                }

                debug_struct.finish()
            }
            FieldsValueKind::Unnamed(fields) => {
                let mut f = f.debug_tuple(&self.0.type_.ident().to_string());
                for value in fields {
                    f.field(&DebugFieldFormatter(value));
                }
                f.finish()
            }
            FieldsValueKind::Unit => {
                write!(f, "{}", self.0.type_.ident())
            }
        }
    }
}

pub struct DebugFieldFormatter<'a>(pub &'a ValueBox);

impl Debug for DebugFieldFormatter<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self.0.display() {
            Ok(text) => write!(f, "{}", text),
            Err(error) => {
                warn!(?error, "display error");
                write!(f, "<error>")
            }
        }
    }
}
