//! Fields of structs and enum variants

use {
    crate::{
        bail,
        context::InterpreterContext,
        ensure,
        error::{Context, ErrorLevel, Result},
        execution::MemoryRef,
        path_resolver::PathContext,
        scope_path::ScopePath,
        type_::Type,
        type_inference::syn_type_to_type,
        value::{FieldsValueKind, ValueBox},
    },
    cadd::convert::IntoType,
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
    // NOTE: IndexMap contains fields in declaration order
    Named(IndexMap<Ident, FieldDefinition>),
    Unnamed(Vec<FieldDefinition>),
    Unit,
}

impl FieldsDefinitionKind {
    pub fn parse(
        context: &InterpreterContext,
        enum_scope_path: &ScopePath,
        item: &syn::Fields,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        match item {
            syn::Fields::Named(fields) => {
                // NOTE: collect in declaration order.
                let fields = fields
                    .named
                    .iter()
                    .enumerate()
                    .map(|(index, f)| {
                        FieldDefinition::parse(context, enum_scope_path, f, index, error_level)
                            .map(|f| (f.ident().expect("missing name for named field").clone(), f))
                    })
                    .collect::<Result<IndexMap<_, _>>>()?;

                Ok(Self::Named(fields))
            }
            syn::Fields::Unnamed(fields) => Ok(Self::Unnamed(
                fields
                    .unnamed
                    .iter()
                    .enumerate()
                    .map(|(index, f)| {
                        FieldDefinition::parse(context, enum_scope_path, f, index, error_level)
                    })
                    .collect::<Result<Vec<_>>>()?,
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

    pub fn try_byte_size(
        &self,
        context: &InterpreterContext,
        span: &Span,
    ) -> Result<Option<usize>> {
        let mut sum = 0;
        match self {
            FieldsDefinitionKind::Named(fields) => {
                for field in fields.values() {
                    let Some(field_size) = field.type_.try_byte_size(context, span)? else {
                        return Ok(None);
                    };
                    sum += field_size;
                }
            }
            FieldsDefinitionKind::Unnamed(fields) => {
                for field in fields {
                    let Some(field_size) = field.type_.try_byte_size(context, span)? else {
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
    ) -> Result<FieldsValueKind> {
        match self {
            FieldsDefinitionKind::Named(fields) => {
                let mut values = HashMap::new();
                let mut pos = 0;
                for field in fields.values() {
                    let size = field.type_.byte_size(context, span)?;
                    let field_bytes = bytes
                        .get(pos..pos + size)
                        .context(ErrorLevel::Detailed, "too few bytes")?;
                    let value = field.type_.value_from_bytes(context, span, field_bytes)?;
                    values.insert(
                        field
                            .ident()
                            .context(ErrorLevel::Detailed, "missing ident for named field")?
                            .clone(),
                        ValueBox::from_boxed(value),
                    );
                    pos += size;
                }
                ensure!(pos == bytes.len(), ErrorLevel::Detailed, "too many bytes");
                Ok(FieldsValueKind::Named(values))
            }
            FieldsDefinitionKind::Unnamed(fields) => {
                let mut values = Vec::new();
                let mut pos = 0;
                for field in fields {
                    let size = field.type_.byte_size(context, span)?;
                    let field_bytes = bytes
                        .get(pos..pos + size)
                        .context(ErrorLevel::Detailed, "too few bytes")?;
                    let value = field.type_.value_from_bytes(context, span, field_bytes)?;
                    values.push(ValueBox::from_boxed(value));
                    pos += size;
                }
                ensure!(pos == bytes.len(), ErrorLevel::Detailed, "too many bytes");
                Ok(FieldsValueKind::Unnamed(values))
            }
            FieldsDefinitionKind::Unit => {
                ensure!(bytes.is_empty(), ErrorLevel::Detailed, "too many bytes");
                Ok(FieldsValueKind::Unit)
            }
        }
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        match self {
            Self::Named(fields) => {
                let fields = fields
                    .iter()
                    .map(|(k, v)| {
                        v.substitute_params(context, span, mapping, error_level)
                            .map(|v| (k.clone(), v))
                    })
                    .collect::<Result<IndexMap<_, _>>>()?;
                Ok(Self::Named(fields))
            }
            Self::Unnamed(fields) => {
                let fields = fields
                    .iter()
                    .map(|f| f.substitute_params(context, span, mapping, error_level))
                    .collect::<Result<Vec<_>>>()?;
                Ok(Self::Unnamed(fields))
            }
            Self::Unit => Ok(Self::Unit),
        }
    }

    pub fn field_offset(
        &self,
        member: &syn::Member,
        context: &InterpreterContext,
    ) -> Result<usize> {
        match self {
            FieldsDefinitionKind::Named(fields) => {
                let syn::Member::Named(ident) = member else {
                    bail!(ErrorLevel::Detailed, "field kind mismatch");
                };
                if !fields.contains_key(ident) {
                    bail!(ErrorLevel::Detailed, "no such field");
                }
                let mut pos = 0;
                for (field_ident, field) in fields {
                    if field_ident == ident {
                        break;
                    }
                    pos += field.type_.byte_size(context, &member.span())?;
                }
                Ok(pos)
            }
            FieldsDefinitionKind::Unnamed(fields) => {
                let syn::Member::Unnamed(index) = member else {
                    bail!(ErrorLevel::Detailed, "field kind mismatch");
                };
                let index = index
                    .index
                    .cinto_type::<usize>()
                    .context(ErrorLevel::Detailed, "invalid index")?;
                if index >= fields.len() {
                    bail!(ErrorLevel::Detailed, "no such field");
                }
                let mut pos = 0;
                for field in &fields[..index] {
                    pos += field.type_.byte_size(context, &member.span())?;
                }
                Ok(pos)
            }
            FieldsDefinitionKind::Unit => bail!(ErrorLevel::Detailed, "no such field"),
        }
    }

    pub fn display(
        &self,
        memory: &MemoryRef,
        context: &InterpreterContext,
        span: &Span,
    ) -> Result<String> {
        match self {
            FieldsDefinitionKind::Named(fields) => {
                if fields.is_empty() {
                    return Ok(String::new());
                }
                let mut pos = 0;
                let mut strings = Vec::new();
                for (ident, field) in fields {
                    let size = field.type_().byte_size(context, span)?;
                    let value_string =
                        field
                            .type_()
                            .display(&memory.slice(pos..pos + size)?, context, span)?;
                    strings.push(format!("{}: {}", ident, value_string));
                    pos += size;
                }
                Ok(format!(" {{ {} }}", strings.iter().format(", ")))
            }
            FieldsDefinitionKind::Unnamed(fields) => {
                let mut pos = 0;
                let mut strings = Vec::new();
                for field in fields {
                    let size = field.type_().byte_size(context, span)?;
                    strings.push(field.type_().display(
                        &memory.slice(pos..pos + size)?,
                        context,
                        span,
                    )?);
                    pos += size;
                }
                Ok(format!("({})", strings.iter().format(", ")))
            }
            FieldsDefinitionKind::Unit => Ok(String::new()),
        }
    }
}

/// Fields of a struct or enum variant, with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldDefinition {
    ident: Option<Ident>,
    type_: Type,
    /// Position of this field within its struct or variant, in declaration order.
    index: usize,
    span: Span,
}

impl FieldDefinition {
    pub fn parse(
        context: &InterpreterContext,
        scope_path: &ScopePath,
        item: &syn::Field,
        index: usize,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            span: item.span().into_owned(),
            ident: item.ident.clone(),
            index,
            type_: syn_type_to_type(
                context,
                scope_path,
                &item.ty,
                PathContext::Regular,
                error_level,
            )?,
        })
    }

    pub fn type_(&self) -> &Type {
        &self.type_
    }

    pub fn ident(&self) -> Option<&Ident> {
        self.ident.as_ref()
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn span(&self) -> &Span {
        &self.span
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            ident: self.ident.clone(),
            type_: self
                .type_
                .substitute_params(context, span, mapping, error_level)?,
            index: self.index,
            span: self.span.clone(),
        })
    }
}
