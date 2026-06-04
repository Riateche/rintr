#![expect(dead_code)]

use {
    crate::{
        context::InterpreterContext, executor::syn_type_to_type, scope::ScopePath, source::Source,
        span::SpanExt, type_::Type, value::ValueBox,
    },
    derive_more::PartialEq,
    proc_macro2::LineColumn,
    std::{collections::HashMap, fmt::Display, ops::Range, sync::Arc},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Span2 {
    source: Option<Source>,
    byte_range: Range<usize>,
    start: LineColumn,
    end: LineColumn,
}

impl From<proc_macro2::Span> for Span2 {
    fn from(value: proc_macro2::Span) -> Self {
        Self {
            source: value.source(),
            byte_range: value.byte_range(),
            start: value.start(),
            end: value.end(),
        }
    }
}

#[derive(Debug)]
struct Ident2Inner {
    str: IdentString,
    span: Span2,
}

/// Identifier string without span information.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IdentString(Arc<str>);

impl IdentString {
    pub fn new(ident: &str) -> Self {
        Self(ident.into())
    }
}

impl From<&syn::Ident> for IdentString {
    fn from(value: &syn::Ident) -> Self {
        IdentString(value.to_string().into())
    }
}

impl Display for IdentString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", &self.0)
    }
}

/// Identifier with span information.
#[derive(Debug, Clone)]
pub struct Ident2(Arc<Ident2Inner>);

impl std::hash::Hash for Ident2 {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.str.hash(state);
    }
}

impl PartialEq for Ident2 {
    fn eq(&self, other: &Self) -> bool {
        self.0.str == other.0.str
    }
}
impl Eq for Ident2 {}

impl Display for Ident2 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", &self.0.str)
    }
}

impl From<&syn::Ident> for Ident2 {
    fn from(value: &syn::Ident) -> Self {
        Self(Arc::new(Ident2Inner {
            str: IdentString(value.to_string().into()),
            span: value.span().into(),
        }))
    }
}

impl PartialEq<Ident2> for syn::Ident {
    fn eq(&self, other: &Ident2) -> bool {
        self == &other.0.str.0
    }
}

#[derive(Debug)]
struct StructDefinitionInner {
    parent_scope: ScopePath,
    ident: Ident2,
    fields: FieldsKind,
    span: Span2,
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
            ident: (&item.ident).into(),
            fields: FieldsKind::parse(context, scope_path, &item.fields)?,
            span: item.span().into(),
        })))
    }
}

#[derive(Debug)]
pub enum FieldsKind {
    Named(HashMap<IdentString, FieldDefinition>),
    Unnamed(Vec<FieldDefinition>),
    Unit,
}

impl FieldsKind {
    pub fn parse(
        context: &mut InterpreterContext,
        scope_path: &ScopePath,
        item: &syn::Fields,
    ) -> anyhow::Result<Self> {
        match item {
            syn::Fields::Named(fields) => Ok(Self::Named(
                fields
                    .named
                    .iter()
                    .map(|f| FieldDefinition::parse(context, scope_path, f))
                    .collect::<anyhow::Result<Vec<_>>>()?
                    .into_iter()
                    .map(|f| (f.ident.as_ref().unwrap().0.str.clone(), f))
                    .collect(),
            )),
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

#[derive(Debug)]
pub struct FieldDefinition {
    ident: Option<Ident2>,
    type_: Type,
    span: Span2,
}

impl FieldDefinition {
    pub fn parse(
        context: &mut InterpreterContext,
        scope_path: &ScopePath,
        item: &syn::Field,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            span: item.span().into(),
            ident: item.ident.as_ref().map(Into::into),
            type_: syn_type_to_type(context, scope_path, &item.ty)?,
        })
    }
}

pub struct StructValue {
    pub type_: StructDefinition,
    pub fields: HashMap<IdentString, ValueBox>,
}
