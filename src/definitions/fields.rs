//! Fields of structs and enum variants

use {
    crate::{
        binding::BindingFrames,
        context::InterpreterContext,
        executor::syn_type_to_type_with_binding_frames,
        name_resolver::PathContext,
        scope_path::ScopePath,
        type_::Type,
        value::{FieldsValueKind, ValueBox},
    },
    anyhow::{Context, ensure},
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{collections::HashMap, fmt::Debug},
    syn::{Ident, spanned::Spanned},
};

/// Contents of a struct or enum variant, with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FieldsDefinitionKind {
    Named {
        by_declaration_order: Vec<FieldDefinition>,
        by_name: IndexMap<Ident, FieldDefinition>,
    },
    Unnamed(Vec<FieldDefinition>),
    Unit,
}

impl FieldsDefinitionKind {
    pub fn parse(
        context: &InterpreterContext,
        enum_scope_path: &ScopePath,
        item: &syn::Fields,
        binding_frames: &BindingFrames,
    ) -> anyhow::Result<Self> {
        match item {
            syn::Fields::Named(fields) => {
                let by_declaration_order = fields
                    .named
                    .iter()
                    .map(|f| FieldDefinition::parse(context, enum_scope_path, f, binding_frames))
                    .collect::<anyhow::Result<Vec<_>>>()?
                    .into_iter()
                    .collect_vec();

                let by_name = by_declaration_order
                    .iter()
                    .map(|f| {
                        (
                            f.ident.clone().expect("missing ident in named field"),
                            f.clone(),
                        )
                    })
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
                    .map(|f| FieldDefinition::parse(context, enum_scope_path, f, binding_frames))
                    .collect::<anyhow::Result<Vec<_>>>()?,
            )),
            syn::Fields::Unit => Ok(Self::Unit),
        }
    }

    /// Returns `true` if the fields definition kind is [`Unit`].
    ///
    /// [`Unit`]: FieldsDefinitionKind::Unit
    #[must_use]
    pub fn is_unit(&self) -> bool {
        matches!(self, Self::Unit)
    }

    /// Returns `true` if the fields definition kind is [`Unnamed`].
    ///
    /// [`Unnamed`]: FieldsDefinitionKind::Unnamed
    #[must_use]
    #[expect(dead_code)]
    pub fn is_unnamed(&self) -> bool {
        matches!(self, Self::Unnamed(..))
    }

    /// Returns `true` if the fields definition kind is [`Named`].
    ///
    /// [`Named`]: FieldsDefinitionKind::Named
    #[must_use]
    #[expect(dead_code)]
    pub fn is_named(&self) -> bool {
        matches!(self, Self::Named { .. })
    }

    pub fn byte_size(&self, context: &InterpreterContext) -> anyhow::Result<Option<usize>> {
        let mut sum = 0;
        match self {
            FieldsDefinitionKind::Named {
                by_declaration_order,
                ..
            } => {
                for field in by_declaration_order {
                    let Some(field_size) = field.type_.byte_size(context)? else {
                        return Ok(None);
                    };
                    sum += field_size;
                }
            }
            FieldsDefinitionKind::Unnamed(fields) => {
                for field in fields {
                    let Some(field_size) = field.type_.byte_size(context)? else {
                        return Ok(None);
                    };
                    sum += field_size;
                }
            }
            FieldsDefinitionKind::Unit => {}
        }
        Ok(Some(sum))
    }

    pub fn value_from_bytes(
        &self,
        context: &InterpreterContext,
        span: &Span,
        bytes: &[u8],
    ) -> anyhow::Result<FieldsValueKind> {
        match self {
            FieldsDefinitionKind::Named {
                by_declaration_order,
                ..
            } => {
                let mut values = HashMap::new();
                let mut pos = 0;
                for field in by_declaration_order {
                    let size = field.type_.byte_size(context)?.context("unsized type")?;
                    let field_bytes = bytes.get(pos..pos + size).context("too few bytes")?;
                    let value = field.type_.value_from_bytes(context, span, field_bytes)?;
                    values.insert(
                        field
                            .ident()
                            .context("missing ident for named field")?
                            .clone(),
                        ValueBox::from_boxed(value),
                    );
                    pos += size;
                }
                ensure!(pos == bytes.len(), "too many bytes");
                Ok(FieldsValueKind::Named(values))
            }
            FieldsDefinitionKind::Unnamed(fields) => {
                let mut values = Vec::new();
                let mut pos = 0;
                for field in fields {
                    let size = field.type_.byte_size(context)?.context("unsized type")?;
                    let field_bytes = bytes.get(pos..pos + size).context("too few bytes")?;
                    let value = field.type_.value_from_bytes(context, span, field_bytes)?;
                    values.push(ValueBox::from_boxed(value));
                    pos += size;
                }
                ensure!(pos == bytes.len(), "too many bytes");
                Ok(FieldsValueKind::Unnamed(values))
            }
            FieldsDefinitionKind::Unit => {
                ensure!(bytes.is_empty(), "too many bytes");
                Ok(FieldsValueKind::Unit)
            }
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
        binding_frames: &BindingFrames,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            span: item.span().into_owned(),
            ident: item.ident.clone(),
            type_: syn_type_to_type_with_binding_frames(
                context,
                scope_path,
                &item.ty,
                Some(binding_frames),
                PathContext::Declaration,
            )?,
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
