use {
    crate::{
        context::InterpreterContext,
        definitions::{
            EnumVariantDefinition, FieldsDefinitionKind, GenericTypeParameter, StructDefinition,
        },
        error::{Error, ErrorId, unsupported},
        executor::{
            ExpressionOutput, execute_expression,
            type_inference::{InferencePoint, infer_generic_params},
        },
        name_resolver::{
            PathContext, StructVariantOrUnion, resolve_path_as_struct_variant_or_union,
        },
        pass_control_flow,
        scope_path::{ScopePath, ScopePathComponent},
        type_::{Type, TypeHint},
        value::{EnumValue, FieldsValueKind, StructValue, ValueBox},
    },
    anyhow::{Context, bail},
    cadd::convert::IntoType,
    indexmap::IndexMap,
    itertools::Itertools,
    std::{collections::HashMap, fmt::Display},
    syn::{ExprStruct, spanned::Spanned},
};

fn missing_fields_error_text<T: Display>(missing: &[T]) -> String {
    if missing.len() > 3 {
        let first_three = format!("`{}`", missing[..3].iter().format(", "));
        format!(
            "fields {} and {} other field{}",
            first_three,
            missing.len() - 3,
            (missing.len() - 3) > 1
        )
    } else if missing.len() > 1 {
        let except_last = format!("`{}`", missing[..missing.len() - 1].iter().format(", "));
        format!("fields {} and {}", except_last, missing.last().unwrap())
    } else {
        format!("field `{}`", missing[0])
    }
}

enum StructVariantOrUnionDefinition {
    Struct(StructDefinition),
    EnumVariant(EnumVariantDefinition),
}

impl StructVariantOrUnionDefinition {
    fn as_type(&self) -> Type {
        match self {
            StructVariantOrUnionDefinition::Struct(definition) => {
                Type::Struct(definition.as_type())
            }
            StructVariantOrUnionDefinition::EnumVariant(definition) => {
                Type::Enum(definition.as_type())
            }
        }
    }

    fn generics(&self) -> &[GenericTypeParameter] {
        match self {
            Self::Struct(definition) => definition.generics(),
            Self::EnumVariant(definition) => definition.enum_generics(),
        }
    }

    fn fields(&self) -> &FieldsDefinitionKind {
        match self {
            StructVariantOrUnionDefinition::Struct(definition) => definition.fields(),
            StructVariantOrUnionDefinition::EnumVariant(definition) => definition.fields(),
        }
    }

    fn error_text(&self) -> String {
        match self {
            StructVariantOrUnionDefinition::Struct(definition) => {
                format!("struct `{}`", definition.ident())
            }
            StructVariantOrUnionDefinition::EnumVariant(definition) => format!(
                "enum variant `{}::{}`",
                definition
                    .enum_scope_path()
                    .last()
                    .map(|i| i.to_string())
                    .unwrap_or_default(),
                definition.ident()
            ),
        }
    }
}

pub fn execute_struct_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprStruct,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    if let Some(qself) = &expr.qself {
        bail!(unsupported(qself, "qualified type path"));
    }
    let resolved = resolve_path_as_struct_variant_or_union(
        context,
        scope_path,
        &expr.path,
        PathContext::Expression,
    )?;
    let definition = match resolved {
        StructVariantOrUnion::Struct(type_) => {
            let Some((parent_scope_path, ScopePathComponent::Type(ident))) =
                type_.struct_scope_path().split_last()
            else {
                bail!("invalid struct path: {type_:?}");
            };
            StructVariantOrUnionDefinition::Struct(
                context
                    .scopes
                    .get(&parent_scope_path)?
                    .type_namespace
                    .get(&ident)
                    .context("missing struct item")?
                    .kind
                    .as_struct()
                    .context("expected struct item")?
                    .definition(context)?,
            )
        }
        StructVariantOrUnion::EnumVariant(variant) => StructVariantOrUnionDefinition::EnumVariant(
            context
                .scopes
                .get(&variant.item.path.enum_scope)?
                .type_namespace
                .get(&variant.item.path.variant)
                .context("missing enum variant definition")?
                .kind
                .as_enum_variant()
                .context("expected enum variant definition")?
                .definition(context)?,
        ),
    };

    let mut generics_mapping = IndexMap::new();
    let mut inference_points = Vec::new();
    if !definition.generics().is_empty()
        && let TypeHint::Exact(expected_type) | TypeHint::Likely(expected_type) = type_hint
    {
        inference_points.push(InferencePoint {
            expected_type: expected_type.clone(),
            provided_type: definition.as_type().clone(),
            span: expr.span().clone().into_owned(),
        });
        generics_mapping = infer_generic_params(
            &[definition.generics()],
            &inference_points,
            &expr.span(),
            false,
        )?;
    }

    let fields = match definition.fields() {
        FieldsDefinitionKind::Named {
            by_name: field_definitions,
            ..
        } => {
            let mut values = HashMap::new();
            for field in &expr.fields {
                match &field.member {
                    syn::Member::Named(ident) => {
                        let ident_str = ident.to_string();
                        let Some(field_definition) = field_definitions.get(&ident_str) else {
                            bail!(Error::new(
                                ErrorId::NoSuchField,
                                ident,
                                format!(
                                    "{} has no field named `{}`",
                                    definition.error_text(),
                                    ident
                                ),
                                "no such field",
                            ));
                        };

                        let expected_field_type = field_definition
                            .type_()
                            .substitute_params(&generics_mapping);

                        let value = pass_control_flow!(execute_expression(
                            context,
                            scope_path,
                            &field.expr,
                            &if definition.generics().is_empty() {
                                TypeHint::Exact(expected_field_type.clone())
                            } else {
                                TypeHint::Likely(expected_field_type.clone())
                            }
                        )?);
                        if definition.generics().is_empty() {
                            if value.type_() != &expected_field_type {
                                bail!(Error::new(
                                    ErrorId::TypeMismatch,
                                    &field.expr,
                                    format!(
                                        "type mismatch: expected {}, provided {}",
                                        expected_field_type,
                                        value.type_()
                                    ),
                                    "type mismatch",
                                ));
                            }
                        } else {
                            inference_points.push(InferencePoint {
                                expected_type: expected_field_type,
                                provided_type: value.type_().clone(),
                                span: field.expr.span().clone().into_owned(),
                            });
                        }
                        let old = values.insert(ident_str, value);
                        if old.is_some() {
                            bail!(Error::new(
                                ErrorId::DuplicateField,
                                ident,
                                format!("field `{}` specified more than once", ident,),
                                "used more than once",
                            ));
                        }
                    }
                    syn::Member::Unnamed(index) => {
                        bail!(Error::new(
                            ErrorId::FieldsKindMismatch,
                            index,
                            format!(
                                "expected named fields for {}, provided number `{}`",
                                definition.error_text(),
                                index.index
                            ),
                            "unexpected number field",
                        ));
                    }
                }
            }

            if values.len() != field_definitions.len() {
                let missing = field_definitions
                    .keys()
                    .filter(|key| !values.contains_key(*key))
                    .collect_vec();
                bail!(Error::new(
                    ErrorId::MissingField,
                    &expr.path,
                    format!(
                        "missing {} in initializer of {}",
                        missing_fields_error_text(&missing),
                        definition.error_text(),
                    ),
                    "missing fields",
                ));
            }

            FieldsValueKind::Named(values)
        }
        FieldsDefinitionKind::Unnamed(field_definitions) => {
            // Use `BTreeMap` for ordering by index.
            let mut values = IndexMap::new();
            for field in &expr.fields {
                match &field.member {
                    syn::Member::Named(ident) => {
                        bail!(Error::new(
                            ErrorId::FieldsKindMismatch,
                            ident,
                            format!(
                                "expected unnamed fields for {}, provided `{}`",
                                definition.error_text(),
                                ident
                            ),
                            "unexpected named field",
                        ));
                    }
                    syn::Member::Unnamed(index) => {
                        let index_value = index.index.cinto_type::<usize>()?;
                        let Some(field_definition) = field_definitions.get(index_value) else {
                            bail!(Error::new(
                                ErrorId::NoSuchField,
                                index,
                                format!(
                                    "{} has no field `{}`",
                                    definition.error_text(),
                                    index.index
                                ),
                                "no such field",
                            ));
                        };

                        let expected_field_type = field_definition
                            .type_()
                            .substitute_params(&generics_mapping);
                        let value = pass_control_flow!(execute_expression(
                            context,
                            scope_path,
                            &field.expr,
                            &if definition.generics().is_empty() {
                                TypeHint::Exact(expected_field_type.clone())
                            } else {
                                TypeHint::Likely(expected_field_type.clone())
                            }
                        )?);
                        if definition.generics().is_empty() {
                            if value.type_() != &expected_field_type {
                                bail!(Error::new(
                                    ErrorId::TypeMismatch,
                                    &field.expr,
                                    format!(
                                        "type mismatch: expected {}, provided {}",
                                        expected_field_type,
                                        value.type_()
                                    ),
                                    "type mismatch",
                                ));
                            }
                        } else {
                            inference_points.push(InferencePoint {
                                expected_type: expected_field_type,
                                provided_type: value.type_().clone(),
                                span: field.expr.span().clone().into_owned(),
                            });
                        }
                        let old = values.insert(index_value, value);
                        if old.is_some() {
                            bail!(Error::new(
                                ErrorId::DuplicateField,
                                index,
                                format!("field `{}` specified more than once", index.index),
                                "used more than once",
                            ));
                        }
                    }
                }
            }

            if values.len() != field_definitions.len() {
                let missing = (0..field_definitions.len())
                    .filter(|key| !values.contains_key(key))
                    .collect_vec();
                bail!(Error::new(
                    ErrorId::MissingField,
                    &expr.path,
                    format!(
                        "missing {} in initializer of {}",
                        missing_fields_error_text(&missing),
                        definition.error_text(),
                    ),
                    "missing fields",
                ));
            }

            FieldsValueKind::Unnamed(values.into_values().collect())
        }
        FieldsDefinitionKind::Unit => {
            if let Some(field) = expr.fields.first() {
                bail!(Error::new(
                    ErrorId::FieldsKindMismatch,
                    &field.member,
                    format!(
                        "expected no fields for {}, provided `{}`",
                        definition.error_text(),
                        match &field.member {
                            syn::Member::Named(ident) => ident.to_string(),
                            syn::Member::Unnamed(index) => index.index.to_string(),
                        }
                    ),
                    "unexpected field",
                ));
            }
            FieldsValueKind::Unit
        }
    };

    if !definition.generics().is_empty() {
        generics_mapping = infer_generic_params(
            &[definition.generics()],
            &inference_points,
            &expr.span(),
            true,
        )?;
    }
    let final_generics = definition
        .generics()
        .iter()
        .map(|param| {
            generics_mapping
                .get(param)
                .with_context(|| {
                    format!(
                        "cannot instantiate function: parameter `{}` is unset",
                        param.ident()
                    )
                })
                .cloned()
        })
        .collect::<anyhow::Result<Vec<_>>>()?;

    match definition {
        StructVariantOrUnionDefinition::Struct(definition) => {
            let value = StructValue::new_validated(definition, final_generics, fields);
            Ok(ExpressionOutput::Value(ValueBox::new(value)))
        }
        StructVariantOrUnionDefinition::EnumVariant(definition) => {
            let value = EnumValue::new_validated(definition, final_generics, fields);
            Ok(ExpressionOutput::Value(ValueBox::new(value)))
        }
    }
}
