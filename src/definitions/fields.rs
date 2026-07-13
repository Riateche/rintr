//! Fields of structs and enum variants

use {
    crate::{
        context::InterpreterContext, executor::syn_type_to_type, name_resolver::PathContext,
        scope_path::ScopePath, type_::Type,
    },
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::fmt::Debug,
    syn::{Ident, spanned::Spanned},
};

/// Contents of a struct or enum variant, with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FieldsDefinitionKind {
    Named {
        by_declaration_order: Vec<FieldDefinition>,
        by_name: IndexMap<String, FieldDefinition>,
    },
    Unnamed(Vec<FieldDefinition>),
    Unit,
}

impl FieldsDefinitionKind {
    pub fn parse(
        context: &InterpreterContext,
        enum_scope_path: &ScopePath,
        item: &syn::Fields,
    ) -> anyhow::Result<Self> {
        match item {
            syn::Fields::Named(fields) => {
                let by_declaration_order = fields
                    .named
                    .iter()
                    .map(|f| FieldDefinition::parse(context, enum_scope_path, f))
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
                    .map(|f| FieldDefinition::parse(context, enum_scope_path, f))
                    .collect::<anyhow::Result<Vec<_>>>()?,
            )),
            syn::Fields::Unit => Ok(Self::Unit),
        }
    }
}

/// Fields of a struct or enum variant, with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldDefinition {
    ident: Option<Ident>,
    type_: Type,
    span: Span,
}

impl FieldDefinition {
    pub fn parse(
        context: &InterpreterContext,
        scope_path: &ScopePath,
        item: &syn::Field,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            span: item.span().into_owned(),
            ident: item.ident.clone(),
            type_: syn_type_to_type(context, scope_path, &item.ty, PathContext::Declaration)?,
        })
    }

    pub fn type_(&self) -> &Type {
        &self.type_
    }

    pub fn ident(&self) -> Option<&Ident> {
        self.ident.as_ref()
    }

    pub fn span(&self) -> &Span {
        &self.span
    }
}
