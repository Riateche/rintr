use {
    crate::{
        bail,
        definitions::{
            FieldDefinition, FieldsDefinitionKind, StructDefinitionKind,
            StructVariantOrUnionDefinition, SubstitutionContext,
        },
        error::{Error, ErrorId, Result, ResultCollector, WithErrSpan},
        path_resolver::PathContext,
        scoped,
        type_::Type,
        type_check::{
            context::AnalysisContext, expression::Expression, member_text,
            missing_fields_error_text,
        },
    },
    cadd::convert::IntoType,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::{Ident, spanned::Spanned},
};

/// Field of `definition` that `member` refers to, if any.
pub fn field_definition<'a>(
    fields: &'a FieldsDefinitionKind,
    member: &syn::Member,
) -> Option<&'a FieldDefinition> {
    match (fields, member) {
        (FieldsDefinitionKind::Named(fields), syn::Member::Named(ident)) => fields.get(ident),
        (FieldsDefinitionKind::Unnamed(fields), syn::Member::Unnamed(index)) => index
            .index
            .try_into_type::<usize>()
            .ok()
            .and_then(|index| fields.get(index)),
        _ => None,
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct FieldValue {
    pub value: Box<Expression>,
    pub member: syn::Member,
    pub span: Span,
}

impl FieldValue {
    pub fn new(node: &scoped::FieldValue, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            value: Box::new(Expression::new(&node.value, context)?),
            member: node.member.clone(),
            span: node.span.clone(),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            value: Box::new(self.value.substitute_params(context)?),
            member: self.member.clone(),
            span: self.span.clone(),
        })
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct StructOrVariantExpression {
    pub definition: StructVariantOrUnionDefinition,
    pub fields: Vec<FieldValue>,
    pub rest: Option<Box<Expression>>,
    /// Span of the struct or variant path, which a missing field is reported against.
    pub path_span: Span,
    pub span: Span,
}

impl StructOrVariantExpression {
    pub fn new(
        span: &Span,
        qself: Option<&syn::QSelf>,
        path: &syn::Path,
        fields: &[scoped::FieldValue],
        rest: Option<&scoped::Expr>,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let (resolution, unknown_factory) = context.resolution();
        let definition = resolution.resolve_path_as_struct_variant_or_union(
            qself,
            path,
            PathContext::Regular,
            unknown_factory,
        )?;

        let mapping = context.insert_unknowns_mapping(definition.params());
        let definition = definition
            .substitute_params(context.substitution(&mapping))
            .or_err_span(span)?;

        Ok(Self {
            definition,
            fields: fields
                .iter()
                .map(|field| FieldValue::new(field, context))
                .collect::<Result<_>>()?,
            rest: rest
                .map(|expr| Expression::new(expr, context))
                .transpose()?
                .map(Box::new),
            path_span: path.span().into_owned(),
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        let definition = results.add_value(
            self.definition
                .substitute_params(context.substitution(context.current_type_substitutions))
                .or_err_span(&self.span),
        );

        for field in &mut self.fields {
            results.add(field.value.resolve(context));
        }
        if let Some(rest) = &mut self.rest {
            results.add(rest.resolve(context));
        }
        if let Some(definition) = definition {
            self.definition = definition;
            results.add(context.equalize_types(
                &self.definition.as_type(),
                &self.span,
                self_type,
                None,
            ));
            results.add(self.check_fields(context));
            for field in &mut self.fields {
                let Some(field_definition) =
                    field_definition(self.definition.fields(), &field.member)
                else {
                    // Already reported by `check_fields`.
                    continue;
                };
                let expected = field_definition.type_();
                // A reference given for a generic field would pin the parameter to it,
                // while the type the value is expected to have may still settle the
                // parameter to something the reference coerces to:
                // `Wrapper { inner: buf }` where `Wrapper<&[u8]>` is expected and `buf` is
                // a `&mut [u8]`. Give that a round to arrive. A value whose type is not
                // visible yet may turn out to be such a reference.
                if context.strength == 0
                    && !context.ensure_full_resolution
                    && expected.is_inference_variable()
                    && (matches!(field.value.type_, Type::Unknown(_) | Type::Infer)
                        || field.value.type_.is_ref()
                        || field.value.type_.is_pointer())
                {
                    continue;
                }
                // A field initializer is a coercion site.
                let may_still_coerce =
                    results.add_value(context.coerce(&mut field.value, expected));
                if may_still_coerce != Some(false) {
                    continue;
                }
                results.add(context.equalize_types(
                    &field.value.type_,
                    &field.value.span,
                    field_definition.type_(),
                    Some(field_definition.span()),
                ));
            }
        }
        results.into()
    }

    /// Check that the initializer names each field of the definition exactly once, and
    /// names nothing else.
    pub fn check_fields(&self, context: &AnalysisContext<'_>) -> Result<()> {
        let mut seen = Vec::new();
        for field in &self.fields {
            let member = &field.member;
            let Some(definition) = field_definition(self.definition.fields(), member) else {
                let (expected_kind, provided) = match (self.definition.fields(), member) {
                    (FieldsDefinitionKind::Named(_), syn::Member::Unnamed(index)) => {
                        ("named", Some(index.index.to_string()))
                    }
                    (FieldsDefinitionKind::Unnamed(_), syn::Member::Named(ident)) => {
                        ("unnamed", Some(ident.to_string()))
                    }
                    _ => ("", None),
                };
                if let Some(provided) = provided {
                    bail!(Error::new(
                        ErrorId::FieldsKindMismatch,
                        member,
                        format!(
                            "expected {expected_kind} fields for {}, provided {}",
                            self.error_text(),
                            if expected_kind == "named" {
                                format!("number `{provided}`")
                            } else {
                                format!("`{provided}`")
                            }
                        ),
                        if expected_kind == "named" {
                            "unexpected number field"
                        } else {
                            "unexpected named field"
                        },
                        context.error_level,
                    ));
                }
                bail!(Error::new(
                    ErrorId::NoSuchField,
                    member,
                    match member {
                        syn::Member::Named(ident) =>
                            format!("{} has no field named `{ident}`", self.error_text()),
                        syn::Member::Unnamed(index) =>
                            format!("{} has no field `{}`", self.error_text(), index.index),
                    },
                    "no such field",
                    context.error_level,
                ));
            };
            if seen.contains(&definition.index()) {
                bail!(Error::new(
                    ErrorId::DuplicateField,
                    member,
                    format!("field `{}` specified more than once", member_text(member)),
                    "used more than once",
                    context.error_level,
                ));
            }
            seen.push(definition.index());
        }

        // Exactly one field of a union is initialized, so there is neither a set of
        // missing fields to report nor anything for `..rest` to fill in.
        if self.definition.is_union() {
            if let Some(rest) = &self.rest {
                bail!(Error::new(
                    ErrorId::InvalidUnionFields,
                    &rest.span,
                    "functional record update syntax requires a struct".to_owned(),
                    "not a struct",
                    context.error_level,
                ));
            }
            if seen.len() != 1 {
                bail!(Error::new(
                    ErrorId::InvalidUnionFields,
                    &self.path_span,
                    "union expressions should have exactly one field".to_owned(),
                    "needs exactly one field",
                    context.error_level,
                ));
            }
            return Ok(());
        }

        // `..rest` supplies whatever was left out.
        if self.rest.is_some() {
            return Ok(());
        }
        let missing = match self.definition.fields() {
            FieldsDefinitionKind::Named(fields) => fields
                .values()
                .filter(|field| !seen.contains(&field.index()))
                .filter_map(|field| field.ident().map(Ident::to_string))
                .collect_vec(),
            FieldsDefinitionKind::Unnamed(fields) => fields
                .iter()
                .filter(|field| !seen.contains(&field.index()))
                .map(|field| field.index().to_string())
                .collect_vec(),
            FieldsDefinitionKind::Unit => Vec::new(),
        };
        if !missing.is_empty() {
            bail!(Error::new(
                ErrorId::MissingField,
                &self.path_span,
                format!(
                    "missing {} in initializer of {}",
                    missing_fields_error_text(&missing),
                    self.error_text(),
                ),
                "missing fields",
                context.error_level,
            ));
        }
        Ok(())
    }

    fn error_text(&self) -> String {
        match &self.definition {
            StructVariantOrUnionDefinition::Struct(definition) => match definition.kind() {
                StructDefinitionKind::Regular(ident) => format!("struct `{}`", ident),
                StructDefinitionKind::Closure => {
                    format!("closure `{}`", definition.struct_scope_path())
                }
            },
            StructVariantOrUnionDefinition::Union(definition) => {
                format!("union `{}`", definition.ident())
            }
            StructVariantOrUnionDefinition::Variant(definition) => format!(
                "enum variant `{}::{}`",
                definition
                    .enum_scope_path()
                    .last()
                    .map(|ident| ident.to_string())
                    .unwrap_or_default(),
                definition.ident()
            ),
        }
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            definition: self.definition.substitute_params(context)?,
            fields: self
                .fields
                .iter()
                .map(|field| field.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            path_span: self.path_span.clone(),
            rest: self
                .rest
                .as_ref()
                .map(|rest| rest.substitute_params(context))
                .transpose()?
                .map(Box::new),
            span: self.span.clone(),
        })
    }
}
