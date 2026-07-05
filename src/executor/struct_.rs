use {
    crate::{
        context::InterpreterContext,
        definitions::{EnumVariantDefinition, FieldsDefinitionKind, StructDefinition},
        error::{Error, ErrorId, unsupported},
        executor::{ExpressionOutput, execute_expression},
        name_resolver::{StructVariantOrUnion, resolve_path_as_struct_variant_or_union},
        pass_control_flow,
        scope_path::{ScopePath, ScopePathComponent},
        type_::TypeHint,
        value::{EnumValue, FieldsValueKind, StructValue, ValueBox},
    },
    anyhow::{Context, bail},
    cadd::convert::IntoType,
    indexmap::IndexMap,
    itertools::Itertools,
    std::{collections::HashMap, fmt::Display},
    syn::ExprStruct,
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

pub fn execute_struct_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprStruct,
) -> anyhow::Result<ExpressionOutput> {
    if let Some(qself) = &expr.qself {
        return Err(unsupported(qself, "qualified type path").into());
    }
    let resolved = resolve_path_as_struct_variant_or_union(context, scope_path, &expr.path)?;
    let definition = match resolved {
        StructVariantOrUnion::Struct(path) => {
            let Some((parent_scope_path, ScopePathComponent::Type(ident))) = path.split_last()
            else {
                bail!("invalid struct path: {path:?}");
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
                .get(&variant.enum_scope)?
                .type_namespace
                .get(&variant.variant)
                .context("missing enum variant definition")?
                .kind
                .as_enum_variant()
                .context("expected enum variant definition")?
                .definition(context)?,
        ),
    };

    let fields_definition = match &definition {
        StructVariantOrUnionDefinition::Struct(definition) => definition.fields(),
        StructVariantOrUnionDefinition::EnumVariant(definition) => definition.fields(),
    };
    let struct_error_text = match &definition {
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
    };
    let fields = match fields_definition {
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
                            return Err(Error::single(
                                ErrorId::NoSuchField,
                                ident,
                                format!("{} has no field named `{}`", struct_error_text, ident),
                                "no such field".into(),
                            )
                            .into());
                        };

                        let value = pass_control_flow!(execute_expression(
                            context,
                            scope_path,
                            &field.expr,
                            &TypeHint::Exact(field_definition.type_().clone()),
                        )?);
                        if value.type_() != field_definition.type_() {
                            return Err(Error::single(
                                ErrorId::TypeMismatch,
                                &field.expr,
                                format!(
                                    "type mismatch: expected {}, provided {}",
                                    field_definition.type_(),
                                    value.type_()
                                ),
                                "type mismatch".into(),
                            )
                            .into());
                        }
                        let old = values.insert(ident_str, value);
                        if old.is_some() {
                            return Err(Error::single(
                                ErrorId::DuplicateField,
                                ident,
                                format!("field `{}` specified more than once", ident,),
                                "used more than once".into(),
                            )
                            .into());
                        }
                    }
                    syn::Member::Unnamed(index) => {
                        return Err(Error::single(
                            ErrorId::FieldsKindMismatch,
                            index,
                            format!(
                                "expected named fields for {}, provided number `{}`",
                                struct_error_text, index.index
                            ),
                            "unexpected number field".into(),
                        )
                        .into());
                    }
                }
            }

            if values.len() != field_definitions.len() {
                let missing = field_definitions
                    .keys()
                    .filter(|key| !values.contains_key(*key))
                    .collect_vec();
                return Err(Error::single(
                    ErrorId::MissingField,
                    &expr.path,
                    format!(
                        "missing {} in initializer of {}",
                        missing_fields_error_text(&missing),
                        struct_error_text,
                    ),
                    "missing fields".into(),
                )
                .into());
            }

            FieldsValueKind::Named(values)
        }
        FieldsDefinitionKind::Unnamed(field_definitions) => {
            // Use `BTreeMap` for ordering by index.
            let mut values = IndexMap::new();
            for field in &expr.fields {
                match &field.member {
                    syn::Member::Named(ident) => {
                        return Err(Error::single(
                            ErrorId::FieldsKindMismatch,
                            ident,
                            format!(
                                "expected unnamed fields for {}, provided `{}`",
                                struct_error_text, ident
                            ),
                            "unexpected named field".into(),
                        )
                        .into());
                    }
                    syn::Member::Unnamed(index) => {
                        let index_value = index.index.cinto_type::<usize>()?;
                        let Some(field_definition) = field_definitions.get(index_value) else {
                            return Err(Error::single(
                                ErrorId::NoSuchField,
                                index,
                                format!("{} has no field `{}`", struct_error_text, index.index),
                                "no such field".into(),
                            )
                            .into());
                        };

                        let value = pass_control_flow!(execute_expression(
                            context,
                            scope_path,
                            &field.expr,
                            &TypeHint::Exact(field_definition.type_().clone()),
                        )?);
                        if value.type_() != field_definition.type_() {
                            return Err(Error::single(
                                ErrorId::TypeMismatch,
                                &field.expr,
                                format!(
                                    "type mismatch: expected {}, provided {}",
                                    field_definition.type_(),
                                    value.type_()
                                ),
                                "type mismatch".into(),
                            )
                            .into());
                        }
                        let old = values.insert(index_value, value);
                        if old.is_some() {
                            return Err(Error::single(
                                ErrorId::DuplicateField,
                                index,
                                format!("field `{}` specified more than once", index.index),
                                "used more than once".into(),
                            )
                            .into());
                        }
                    }
                }
            }

            if values.len() != field_definitions.len() {
                let missing = (0..field_definitions.len())
                    .filter(|key| !values.contains_key(key))
                    .collect_vec();
                return Err(Error::single(
                    ErrorId::MissingField,
                    &expr.path,
                    format!(
                        "missing {} in initializer of {}",
                        missing_fields_error_text(&missing),
                        struct_error_text,
                    ),
                    "missing fields".into(),
                )
                .into());
            }

            FieldsValueKind::Unnamed(values.into_values().collect())
        }
        FieldsDefinitionKind::Unit => {
            if let Some(field) = expr.fields.first() {
                return Err(Error::single(
                    ErrorId::FieldsKindMismatch,
                    &field.member,
                    format!(
                        "expected no fields for {}, provided `{}`",
                        struct_error_text,
                        match &field.member {
                            syn::Member::Named(ident) => ident.to_string(),
                            syn::Member::Unnamed(index) => index.index.to_string(),
                        }
                    ),
                    "unexpected field".into(),
                )
                .into());
            }
            FieldsValueKind::Unit
        }
    };

    match definition {
        StructVariantOrUnionDefinition::Struct(definition) => {
            let value = StructValue::new_validated(definition, Vec::new(), fields);
            Ok(ExpressionOutput::Value(ValueBox::new(value)))
        }
        StructVariantOrUnionDefinition::EnumVariant(definition) => {
            let value = EnumValue::new_validated(definition, Vec::new(), fields);
            Ok(ExpressionOutput::Value(ValueBox::new(value)))
        }
    }
}
