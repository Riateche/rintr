//! Fields of structs and enum variants

use {
    crate::{
        bail,
        definitions::{Bounds, SubstitutionContext},
        error::{Context, ErrorLevel, Result, WithErrSpan},
        execution::MemoryRef,
        packages::Definitions,
        path_resolver::PathContext,
        scope_path::ScopePath,
        type_::{Type, syn_type_to_type},
    },
    cadd::convert::IntoType,
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{fmt::Debug, iter},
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
        context: Definitions<'_>,
        enum_scope_path: &ScopePath,
        item: &syn::Fields,
        current_bounds: &Bounds,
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
                        FieldDefinition::parse(
                            context,
                            enum_scope_path,
                            f,
                            index,
                            current_bounds,
                            error_level,
                        )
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
                        FieldDefinition::parse(
                            context,
                            enum_scope_path,
                            f,
                            index,
                            current_bounds,
                            error_level,
                        )
                    })
                    .collect::<Result<Vec<_>>>()?,
            )),
            syn::Fields::Unit => Ok(Self::Unit),
        }
    }

    pub fn fields<'a>(&'a self) -> Box<dyn Iterator<Item = &'a FieldDefinition> + 'a> {
        match self {
            FieldsDefinitionKind::Named(fields) => Box::new(fields.values()),
            FieldsDefinitionKind::Unnamed(fields) => Box::new(fields.iter()),
            FieldsDefinitionKind::Unit => Box::new(iter::empty()),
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

    pub fn try_byte_size(&self, context: Definitions<'_>) -> Result<Option<usize>> {
        let mut sum = 0;
        match self {
            FieldsDefinitionKind::Named(fields) => {
                for field in fields.values() {
                    let Some(field_size) = field.type_.try_byte_size(context)? else {
                        return Ok(None);
                    };
                    sum += field_size;
                }
            }
            FieldsDefinitionKind::Unnamed(fields) => {
                for field in fields {
                    let Some(field_size) = field.type_.try_byte_size(context)? else {
                        return Ok(None);
                    };
                    sum += field_size;
                }
            }
            FieldsDefinitionKind::Unit => {}
        }
        Ok(Some(sum))
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        match self {
            Self::Named(fields) => {
                let fields = fields
                    .iter()
                    .map(|(k, v)| v.substitute_params(context).map(|v| (k.clone(), v)))
                    .collect::<Result<IndexMap<_, _>>>()?;
                Ok(Self::Named(fields))
            }
            Self::Unnamed(fields) => {
                let fields = fields
                    .iter()
                    .map(|f| f.substitute_params(context))
                    .collect::<Result<Vec<_>>>()?;
                Ok(Self::Unnamed(fields))
            }
            Self::Unit => Ok(Self::Unit),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            FieldsDefinitionKind::Named(fields) => fields.len(),
            FieldsDefinitionKind::Unnamed(fields) => fields.len(),
            FieldsDefinitionKind::Unit => 0,
        }
    }

    /// The type of the field at `index`, in declaration order.
    pub fn field_at_index(&self, index: usize) -> Result<&FieldDefinition> {
        match self {
            FieldsDefinitionKind::Named(fields) => fields.get_index(index).map(|(_, field)| field),
            FieldsDefinitionKind::Unnamed(fields) => fields.get(index),
            FieldsDefinitionKind::Unit => None,
        }
        .context(ErrorLevel::Detailed, "no such field")
    }

    /// The type of the field at `index`, in declaration order.
    pub fn field_type(&self, index: usize) -> Result<&Type> {
        self.field_at_index(index).map(|f| f.type_())
    }

    /// The name of the field at `index`, or `None` when the fields are unnamed.
    ///
    /// An index past the end is an error, not an unnamed field.
    pub fn field_name(&self, index: usize) -> Result<Option<&Ident>> {
        if index >= self.len() {
            bail!(
                ErrorLevel::Detailed,
                "field index {index} is out of range for {} field(s)",
                self.len()
            );
        }
        match self {
            FieldsDefinitionKind::Named(fields) => {
                Ok(fields.get_index(index).map(|(name, _)| name))
            }
            FieldsDefinitionKind::Unnamed(_) | FieldsDefinitionKind::Unit => Ok(None),
        }
    }

    /// The position of `member` in declaration order, which is also its position in memory.
    ///
    /// Lowering resolves field names to positions once, so nothing has to look an ident up
    /// again while the program runs.
    pub fn field_offset(&self, member: &syn::Member, context: Definitions<'_>) -> Result<usize> {
        // Everything below is an invariant analysis should already have checked, so none
        // of it names a location; `member` is the one the caller cares about.
        self.field_offset_inner(member, context).or_err_span(member)
    }

    fn field_offset_inner(&self, member: &syn::Member, context: Definitions<'_>) -> Result<usize> {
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
                    pos += field.type_.byte_size(context)?;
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
                    pos += field.type_.byte_size(context)?;
                }
                Ok(pos)
            }
            FieldsDefinitionKind::Unit => bail!(ErrorLevel::Detailed, "no such field"),
        }
    }

    pub fn field_index(&self, member: &syn::Member) -> Result<usize> {
        self.field_index_inner(member).or_err_span(member)
    }

    fn field_index_inner(&self, member: &syn::Member) -> Result<usize> {
        match (self, member) {
            (FieldsDefinitionKind::Named(fields), syn::Member::Named(ident)) => fields
                .get_index_of(ident)
                .context(ErrorLevel::Detailed, "no such field"),
            (FieldsDefinitionKind::Unnamed(fields), syn::Member::Unnamed(index)) => {
                let index = index
                    .index
                    .cinto_type::<usize>()
                    .context(ErrorLevel::Detailed, "invalid index")?;
                if index >= fields.len() {
                    bail!(ErrorLevel::Detailed, "no such field");
                }
                Ok(index)
            }
            _ => bail!(ErrorLevel::Detailed, "field kind mismatch"),
        }
    }

    pub fn display(&self, memory: &MemoryRef, context: Definitions<'_>) -> Result<String> {
        match self {
            FieldsDefinitionKind::Named(fields) => {
                if fields.is_empty() {
                    return Ok(String::new());
                }
                let mut pos = 0;
                let mut strings = Vec::new();
                for (ident, field) in fields {
                    let size = field.type_().byte_size(context)?;
                    let value_string = field
                        .type_()
                        .display_value(&memory.slice(pos..pos + size)?, context)?;
                    strings.push(format!("{}: {}", ident, value_string));
                    pos += size;
                }
                Ok(format!(" {{ {} }}", strings.iter().format(", ")))
            }
            FieldsDefinitionKind::Unnamed(fields) => {
                let mut pos = 0;
                let mut strings = Vec::new();
                for field in fields {
                    let size = field.type_().byte_size(context)?;
                    strings.push(
                        field
                            .type_()
                            .display_value(&memory.slice(pos..pos + size)?, context)?,
                    );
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
        context: Definitions<'_>,
        scope_path: &ScopePath,
        item: &syn::Field,
        index: usize,
        current_bounds: &Bounds,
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
                current_bounds,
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

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            ident: self.ident.clone(),
            type_: self.type_.substitute_params(context)?,
            index: self.index,
            span: self.span.clone(),
        })
    }
}
