use {
    crate::{
        Context, ErrorLevel, bail,
        definitions::{
            FieldDefinition, FieldsDefinitionKind, StructOrVariantDefinition,
            StructVariantOrUnionDefinition, SubstitutionContext,
        },
        error::{Error, ErrorId, Result, WithErrSpan},
        execution::{ExecutionContext, MemoryRef, Place, Projection},
        type_::Type,
        type_check::{context::AnalysisContext, member_text, pattern::Pattern},
    },
    cadd::convert::IntoType,
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, collections::HashSet, sync::Arc},
    syn::spanned::Spanned,
};

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynPatStructOrVariant {
    Ident(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatIdent>,
    ),
    Path(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatPath>,
    ),
    Struct(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatStruct>,
    ),
    Tuple(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatTupleStruct>,
    ),
    Generated(Span),
}

impl SynPatStructOrVariant {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynPatStructOrVariant::Ident(v) => v.span(),
            SynPatStructOrVariant::Path(v) => v.span(),
            SynPatStructOrVariant::Struct(v) => v.span(),
            SynPatStructOrVariant::Tuple(v) => v.span(),
            SynPatStructOrVariant::Generated(v) => v.span(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructOrVariantPattern {
    pub definition: StructVariantOrUnionDefinition,
    pub fields: PatternFields,
    pub syn_repr: SynPatStructOrVariant,
}

impl StructOrVariantPattern {
    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        self.definition = self
            .definition
            .substitute_params(context.substitution(context.current_type_substitutions))
            .or_err_span(&self.syn_repr.span())?;
        for field in self.fields.fields_mut() {
            field.resolve(context)?;
        }
        context.equalize_types(
            &self.definition.as_type(),
            &self.syn_repr.span(),
            self_type,
            None,
        )
    }

    pub fn match_value(
        &self,
        place: &Place,
        value: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        let fields_layout = match &self.definition {
            StructVariantOrUnionDefinition::Struct(definition) => {
                let memory_layout =
                    Type::Struct(definition.as_type()).memory_layout(context.definitions)?;
                let struct_memory_layout = memory_layout
                    .kind
                    .as_struct_or_tuple()
                    .context(ErrorLevel::Detailed, "struct memory layout kind mismatch")?;
                struct_memory_layout.fields.clone()
            }
            StructVariantOrUnionDefinition::Union(definition) => {
                let memory_layout =
                    Type::Union(definition.as_type()).memory_layout(context.definitions)?;
                let union_memory_layout = memory_layout
                    .kind
                    .as_union()
                    .context(ErrorLevel::Detailed, "union memory layout kind mismatch")?;
                union_memory_layout.fields.clone()
            }
            StructVariantOrUnionDefinition::Variant(definition) => {
                let memory_layout =
                    Type::Enum(definition.as_type()).memory_layout(context.definitions)?;
                let enum_memory_layout = memory_layout
                    .kind
                    .as_enum()
                    .context(ErrorLevel::Detailed, "enum memory layout kind mismatch")?;

                let variant_memory_layout = if let Some(discriminant_byte_range) =
                    enum_memory_layout.discriminant_byte_range.clone()
                {
                    let discriminant = value.slice(discriminant_byte_range)?;
                    let variant_memory_layout = enum_memory_layout
                        .variants
                        .iter()
                        .find(|v| {
                            discriminant
                                .data_equals_slice(&v.discriminant)
                                .is_ok_and(|x| x)
                        })
                        .context(ErrorLevel::Detailed, "invalid discriminant value")?;
                    if variant_memory_layout.variant.ident() != definition.ident() {
                        return Ok(false);
                    }
                    variant_memory_layout
                } else {
                    enum_memory_layout
                        .variants
                        .first()
                        .context(ErrorLevel::Detailed, "empty enum encountered at run time")?
                };

                variant_memory_layout.fields.clone()
            }
        };

        for field in self.fields.fields() {
            let field_layout = fields_layout.get(field.field_definition.index()).context(
                ErrorLevel::Detailed,
                "invalid field index in field definition",
            )?;

            let value_slice = if let Some(size) = field_layout.layout.size {
                value
                    .slice(field_layout.offset..field_layout.offset + size)
                    .with_err_span(&self.syn_repr.span())?
            } else {
                // Only possible for last field.
                value.slice(field_layout.offset..)?
            };
            let field_place = place.clone().project(Projection::Field {
                index: field.field_definition.index(),
                name: field.field_definition.ident().cloned(),
            });
            if !field
                .pattern
                .match_value(&field_place, &value_slice, context)?
            {
                return Ok(false);
            }
        }

        Ok(true)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            definition: self.definition.substitute_params(context)?,
            fields: self.fields.substitute_params(context)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatternField {
    pub pattern: Box<Pattern>,
    pub field_definition: FieldDefinition,
    pub syn_repr: SynPatOrPatField,
}

impl PatternField {
    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
        self.field_definition = self
            .field_definition
            .substitute_params(context.substitution(context.current_type_substitutions))
            .or_err_span(&self.syn_repr.span())?;
        self.pattern.resolve(context)?;
        context.equalize_types(
            &self.pattern.type_,
            &self.pattern.syn_repr.span(),
            self.field_definition.type_(),
            None,
        )
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            pattern: Box::new(self.pattern.substitute_params(context)?),
            field_definition: self.field_definition.substitute_params(context)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynPatOrPatField {
    Pat(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::Pat>,
    ),
    PatField(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::FieldPat>,
    ),
    Generated(Span),
}

impl SynPatOrPatField {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynPatOrPatField::Pat(pat) => pat.span(),
            SynPatOrPatField::PatField(pat) => pat.span(),
            SynPatOrPatField::Generated(span) => Cow::Borrowed(span),
        }
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub enum PatternFields {
    Named {
        // in syn_repr: rest
        fields: Vec<PatternField>,
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        syn_repr: Arc<syn::PatStruct>,
    },
    Unnamed {
        fields: Vec<PatternField>,
        syn_repr: SynPatTupleOrNamedStruct,
    },
    Unit,
}

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynPatTupleOrNamedStruct {
    Tuple(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatTupleStruct>,
    ),
    Named(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::PatStruct>,
    ),
    Generated(Span),
}

impl PatternFields {
    pub fn from_tuple_struct_pattern(
        syn_repr: Arc<syn::PatTupleStruct>,
        definition: &StructOrVariantDefinition,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        if let FieldsDefinitionKind::Unnamed(fields) = definition.fields() {
            if fields.len() != syn_repr.elems.len() {
                bail!(Error::new(
                    ErrorId::InvalidPattern,
                    &syn_repr.elems,
                    format!(
                        "this pattern has {} fields, but the corresponding tuple struct has {} fields",
                        syn_repr.elems.len(),
                        fields.len()
                    ),
                    "invalid number of fields",
                    context.error_level
                ));
            }
            let mut output_fields = Vec::new();
            for (syn_pattern, field_definition) in syn_repr.elems.iter().zip(fields) {
                let pattern = Pattern::new(syn_pattern.clone(), context)?;
                output_fields.push(PatternField {
                    pattern: Box::new(pattern),
                    field_definition: field_definition.clone(),
                    syn_repr: Arc::new(syn_pattern.clone()).into(),
                });
            }
            Ok(PatternFields::Unnamed {
                fields: output_fields,
                syn_repr: syn_repr.clone().into(),
            })
        } else {
            bail!(Error::new(
                ErrorId::ExpectedTupleStructOrVariant,
                &syn_repr,
                format!(
                    "expected tuple struct or tuple variant, found {}",
                    definition.description_for_error()
                ),
                "not a valid pattern",
                context.error_level,
            ));
        }
    }

    pub fn from_struct_pattern(
        syn_repr: Arc<syn::PatStruct>,
        definition: &StructVariantOrUnionDefinition,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        match definition.fields() {
            FieldsDefinitionKind::Named(fields) => {
                let mut seen = HashSet::new();
                let mut output_fields = Vec::new();
                for field in &syn_repr.fields {
                    let field_definition = match &field.member {
                        syn::Member::Named(ident) => fields.get(ident).cloned(),
                        syn::Member::Unnamed(_) => None,
                    };
                    let field_definition = field_definition.ok_or_else(|| {
                        Error::new(
                            ErrorId::NoSuchField,
                            &field.member,
                            format!(
                                "{} has no field `{}`",
                                definition.description_for_error(),
                                member_text(&field.member)
                            ),
                            "no such field",
                            context.error_level,
                        )
                    })?;
                    output_fields.push(PatternField {
                        pattern: Box::new(Pattern::new((*field.pat).clone(), context)?),
                        field_definition,
                        syn_repr: Arc::new(field.clone()).into(),
                    });
                    if !seen.insert(&field.member) {
                        bail!(Error::new(
                            ErrorId::DuplicateField,
                            &field.member,
                            format!(
                                "field `{}` bound multiple times in the pattern",
                                member_text(&field.member)
                            ),
                            "multiple uses of the same field",
                            context.error_level,
                        ));
                    }
                }
                if definition.is_union() {
                    if syn_repr.rest.is_some() {
                        bail!(Error::new(
                            ErrorId::InvalidPattern,
                            &syn_repr,
                            "`..` cannot be used in union patterns".to_owned(),
                            "not allowed here",
                            context.error_level,
                        ));
                    }
                    // Binding two fields would read the same bytes two ways and claim both
                    // are live, so Rust allows exactly one.
                    if output_fields.len() != 1 {
                        bail!(Error::new(
                            ErrorId::InvalidPattern,
                            &syn_repr,
                            "union patterns should have exactly one field".to_owned(),
                            "needs exactly one field",
                            context.error_level,
                        ));
                    }
                }
                Ok(Self::Named {
                    fields: output_fields,
                    syn_repr,
                })
            }
            FieldsDefinitionKind::Unnamed(fields) => {
                let mut seen = HashSet::new();
                let mut output_fields = Vec::new();
                for field in &syn_repr.fields {
                    let field_definition = match &field.member {
                        syn::Member::Named(_) => None,
                        syn::Member::Unnamed(index) => index
                            .index
                            .try_into_type::<usize>()
                            .ok()
                            .and_then(|index| fields.get(index).cloned()),
                    };
                    let field_definition = field_definition.ok_or_else(|| {
                        Error::new(
                            ErrorId::NoSuchField,
                            &field.member,
                            format!(
                                "{} has no field `{}`",
                                definition.description_for_error(),
                                member_text(&field.member)
                            ),
                            "no such field",
                            context.error_level,
                        )
                    })?;
                    output_fields.push(PatternField {
                        pattern: Box::new(Pattern::new((*field.pat).clone(), context)?),
                        field_definition,
                        syn_repr: Arc::new(field.clone()).into(),
                    });
                    if !seen.insert(&field.member) {
                        bail!(Error::new(
                            ErrorId::DuplicateField,
                            &field.member,
                            format!(
                                "field `{}` bound multiple times in the pattern",
                                member_text(&field.member)
                            ),
                            "multiple uses of the same field",
                            context.error_level,
                        ));
                    }
                }
                Ok(Self::Unnamed {
                    fields: output_fields,
                    syn_repr: syn_repr.into(),
                })
            }
            FieldsDefinitionKind::Unit => {
                if let Some(field) = syn_repr.fields.first() {
                    bail!(Error::new(
                        ErrorId::NoSuchField,
                        &field.member,
                        format!(
                            "{} has no field `{}`",
                            definition.description_for_error(),
                            member_text(&field.member)
                        ),
                        "no such field",
                        context.error_level,
                    ));
                }
                Ok(Self::Unit)
            }
        }
    }

    pub fn fields_mut(&mut self) -> &mut [PatternField] {
        match self {
            PatternFields::Named { fields, .. } => fields,
            PatternFields::Unnamed { fields, .. } => fields,
            PatternFields::Unit => &mut [],
        }
    }

    pub fn fields(&self) -> &[PatternField] {
        match self {
            PatternFields::Named { fields, .. } => fields,
            PatternFields::Unnamed { fields, .. } => fields,
            PatternFields::Unit => &[],
        }
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let substitute_fields = |fields: &[PatternField]| {
            fields
                .iter()
                .map(|field| field.substitute_params(context))
                .collect::<Result<Vec<_>>>()
        };
        Ok(match self {
            PatternFields::Named { fields, syn_repr } => PatternFields::Named {
                fields: substitute_fields(fields)?,
                syn_repr: syn_repr.clone(),
            },
            PatternFields::Unnamed { fields, syn_repr } => PatternFields::Unnamed {
                fields: substitute_fields(fields)?,
                syn_repr: syn_repr.clone(),
            },
            PatternFields::Unit => PatternFields::Unit,
        })
    }
}
