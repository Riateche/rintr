#![expect(dead_code)]

use {
    crate::{
        context::InterpreterContext, executor::syn_type_to_type, scope::ScopePath, source::Source,
        span::SpanExt, type_::Type,
    },
    proc_macro2::LineColumn,
    std::{collections::HashMap, ops::Range, sync::Arc},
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

/// Identifier with span information.
#[derive(Debug, Clone)]
pub struct Ident2(Arc<Ident2Inner>);

impl From<&syn::Ident> for Ident2 {
    fn from(value: &syn::Ident) -> Self {
        Self(Arc::new(Ident2Inner {
            str: IdentString(value.to_string().into()),
            span: value.span().into(),
        }))
    }
}

pub struct StructDefinition {
    ident: Ident2,
    fields: FieldsKind,
    span: Span2,
}

impl StructDefinition {
    pub fn parse(
        context: &mut InterpreterContext,
        scope_path: &ScopePath,
        value: &syn::ItemStruct,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            ident: (&value.ident).into(),
            fields: FieldsKind::parse(context, scope_path, &value.fields)?,
            span: value.span().into(),
        })
    }
}

pub enum FieldsKind {
    Named(HashMap<IdentString, FieldDefinition>),
    Unnamed(Vec<FieldDefinition>),
    Unit,
}

impl FieldsKind {
    pub fn parse(
        context: &mut InterpreterContext,
        scope_path: &ScopePath,
        value: &syn::Fields,
    ) -> anyhow::Result<Self> {
        match value {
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

pub struct FieldDefinition {
    ident: Option<Ident2>,
    type_: Type,
    span: Span2,
}

impl FieldDefinition {
    pub fn parse(
        context: &mut InterpreterContext,
        scope_path: &ScopePath,
        value: &syn::Field,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            span: value.span().into(),
            ident: value.ident.as_ref().map(Into::into),
            type_: syn_type_to_type(context, scope_path, &value.ty)?,
        })
    }
}
