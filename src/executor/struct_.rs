use {
    crate::{
        bail1,
        definitions::{
            EnumVariantDefinition, FieldsDefinitionKind, StructDefinition, TypeParameters,
        },
        error::{Context1, Error, ErrorId, Result, unsupported},
        executor::{
            ExecutionContext, ExpressionOutput, execute_expression, missing_fields_error_text,
            type_inference::{InferencePoint, infer_generic_params},
        },
        name_resolver::{
            PathContext, StructVariantOrUnion, resolve_path_as_struct_variant_or_union,
        },
        pass_control_flow,
        scope_path::ScopePath,
        type_::{Type, TypeHint},
        value::{EnumValue, FieldsValueKind, StructValue, ValueBox},
    },
    cadd::convert::IntoType,
    indexmap::IndexMap,
    itertools::Itertools,
    std::collections::HashMap,
    syn::{ExprStruct, spanned::Spanned},
};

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

    fn type_params(&self) -> &TypeParameters {
        match self {
            Self::Struct(definition) => definition.type_params(),
            Self::EnumVariant(definition) => definition.enum_().type_params(),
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
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr: &ExprStruct,
    type_hint: &TypeHint,
) -> Result<ExpressionOutput> {
    if let Some(qself) = &expr.qself {
        bail1!(unsupported(
            qself,
            "qualified type path",
            context.error_level
        ));
    }
    let resolved = resolve_path_as_struct_variant_or_union(
        context.interpreter,
        context.binding_frames,
        scope_path,
        expr.qself.as_ref(),
        &expr.path,
        PathContext::Expression,
        context.error_level,
    )?;
    let definition = match resolved {
        StructVariantOrUnion::Struct(type_) => StructVariantOrUnionDefinition::Struct(
            context
                .interpreter
                .scopes
                .struct_item(type_.struct_scope_path())?
                .definition(context.interpreter, context.error_level)?,
        ),
        StructVariantOrUnion::EnumVariant(variant) => StructVariantOrUnionDefinition::EnumVariant(
            context
                .interpreter
                .scopes
                .get(&variant.item.path().enum_scope)?
                .type_namespace
                .get(&variant.item.path().variant)
                .context1(context.error_level, "missing enum variant definition")?
                .kind
                .as_enum_variant()
                .context1(context.error_level, "expected enum variant definition")?
                .definition(context.interpreter, context.error_level)?,
        ),
    };

    let mut generics_mapping = IndexMap::new();
    let mut inference_points = Vec::new();
    if !definition.type_params().params().is_empty()
        && let TypeHint::Exact(expected_type) | TypeHint::Likely(expected_type) = type_hint
    {
        inference_points.push(InferencePoint {
            expected_type: expected_type.clone(),
            provided_type: definition.as_type().clone(),
            span: expr.span().clone().into_owned(),
        });
        generics_mapping = infer_generic_params(&inference_points, context.error_level)?;
    }

    let fields = match definition.fields() {
        FieldsDefinitionKind::Named(fields) => {
            let mut values = HashMap::new();
            for field in &expr.fields {
                match &field.member {
                    syn::Member::Named(ident) => {
                        let Some(field_definition) = fields.get(ident) else {
                            bail1!(Error::new(
                                ErrorId::NoSuchField,
                                ident,
                                format!(
                                    "{} has no field named `{}`",
                                    definition.error_text(),
                                    ident
                                ),
                                "no such field",
                                context.error_level,
                            ));
                        };

                        let expected_field_type = field_definition.type_().substitute_params(
                            context.interpreter,
                            &expr.span(),
                            &generics_mapping,
                            context.error_level,
                        )?;

                        let value = pass_control_flow!(execute_expression(
                            context.reborrow(),
                            scope_path,
                            &field.expr,
                            &if definition.type_params().params().is_empty() {
                                TypeHint::Exact(expected_field_type.clone())
                            } else {
                                TypeHint::Likely(expected_field_type.clone())
                            }
                        )?);
                        if definition.type_params().params().is_empty() {
                            if value.type_() != &expected_field_type {
                                bail1!(Error::new(
                                    ErrorId::TypeMismatch,
                                    &field.expr,
                                    format!(
                                        "type mismatch: expected `{}`, provided `{}`",
                                        expected_field_type,
                                        value.type_()
                                    ),
                                    "type mismatch",
                                    context.error_level,
                                ));
                            }
                        } else {
                            inference_points.push(InferencePoint {
                                expected_type: expected_field_type,
                                provided_type: value.type_().clone(),
                                span: field.expr.span().clone().into_owned(),
                            });
                        }
                        let canonical_ident = field_definition
                            .ident()
                            .context1(context.error_level, "missing ident in named field")?
                            .clone();
                        let old = values.insert(canonical_ident, value);
                        if old.is_some() {
                            bail1!(Error::new(
                                ErrorId::DuplicateField,
                                ident,
                                format!("field `{}` specified more than once", ident,),
                                "used more than once",
                                context.error_level,
                            ));
                        }
                    }
                    syn::Member::Unnamed(index) => {
                        bail1!(Error::new(
                            ErrorId::FieldsKindMismatch,
                            index,
                            format!(
                                "expected named fields for {}, provided number `{}`",
                                definition.error_text(),
                                index.index
                            ),
                            "unexpected number field",
                            context.error_level,
                        ));
                    }
                }
            }

            if values.len() != fields.len() {
                let missing = fields
                    .keys()
                    .filter(|key| !values.contains_key(*key))
                    .collect_vec();
                bail1!(Error::new(
                    ErrorId::MissingField,
                    &expr.path,
                    format!(
                        "missing {} in initializer of {}",
                        missing_fields_error_text(&missing),
                        definition.error_text(),
                    ),
                    "missing fields",
                    context.error_level,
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
                        bail1!(Error::new(
                            ErrorId::FieldsKindMismatch,
                            ident,
                            format!(
                                "expected unnamed fields for {}, provided `{}`",
                                definition.error_text(),
                                ident
                            ),
                            "unexpected named field",
                            context.error_level,
                        ));
                    }
                    syn::Member::Unnamed(index) => {
                        let index_value = index
                            .index
                            .cinto_type::<usize>()
                            .context1(context.error_level, "invalid tuple field index")?;
                        let Some(field_definition) = field_definitions.get(index_value) else {
                            bail1!(Error::new(
                                ErrorId::NoSuchField,
                                index,
                                format!(
                                    "{} has no field `{}`",
                                    definition.error_text(),
                                    index.index
                                ),
                                "no such field",
                                context.error_level,
                            ));
                        };

                        let expected_field_type = field_definition.type_().substitute_params(
                            context.interpreter,
                            &field.span(),
                            &generics_mapping,
                            context.error_level,
                        )?;
                        let value = pass_control_flow!(execute_expression(
                            context.reborrow(),
                            scope_path,
                            &field.expr,
                            &if definition.type_params().params().is_empty() {
                                TypeHint::Exact(expected_field_type.clone())
                            } else {
                                TypeHint::Likely(expected_field_type.clone())
                            }
                        )?);
                        if definition.type_params().params().is_empty() {
                            if value.type_() != &expected_field_type {
                                bail1!(Error::new(
                                    ErrorId::TypeMismatch,
                                    &field.expr,
                                    format!(
                                        "type mismatch: expected `{}`, provided `{}`",
                                        expected_field_type,
                                        value.type_()
                                    ),
                                    "type mismatch",
                                    context.error_level,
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
                            bail1!(Error::new(
                                ErrorId::DuplicateField,
                                index,
                                format!("field `{}` specified more than once", index.index),
                                "used more than once",
                                context.error_level,
                            ));
                        }
                    }
                }
            }

            if values.len() != field_definitions.len() {
                let missing = (0..field_definitions.len())
                    .filter(|key| !values.contains_key(key))
                    .collect_vec();
                bail1!(Error::new(
                    ErrorId::MissingField,
                    &expr.path,
                    format!(
                        "missing {} in initializer of {}",
                        missing_fields_error_text(&missing),
                        definition.error_text(),
                    ),
                    "missing fields",
                    context.error_level,
                ));
            }

            FieldsValueKind::Unnamed(values.into_values().collect())
        }
        FieldsDefinitionKind::Unit => {
            if let Some(field) = expr.fields.first() {
                bail1!(Error::new(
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
                    context.error_level,
                ));
            }
            FieldsValueKind::Unit
        }
    };

    if !definition.type_params().params().is_empty() {
        generics_mapping = infer_generic_params(&inference_points, context.error_level)?;
    }
    let params = definition.type_params().substitute_params(
        context.interpreter,
        &expr.span(),
        &generics_mapping,
        context.error_level,
    )?;
    let final_generics = params.values().to_vec();

    match definition {
        StructVariantOrUnionDefinition::Struct(definition) => {
            let mapping = definition.type_params().create_mapping(&final_generics)?;

            let value = StructValue::new_validated(
                definition.substitute_params(
                    context.interpreter,
                    &expr.span(),
                    &mapping,
                    context.error_level,
                )?,
                fields,
            );
            Ok(ExpressionOutput::Value(ValueBox::new(value)))
        }
        StructVariantOrUnionDefinition::EnumVariant(definition) => {
            let mapping = definition
                .enum_()
                .type_params()
                .create_mapping(&final_generics)?;

            let value = EnumValue::new_validated(
                definition.substitute_params(
                    context.interpreter,
                    &expr.span(),
                    &mapping,
                    context.error_level,
                )?,
                fields,
            );
            Ok(ExpressionOutput::Value(ValueBox::new(value)))
        }
    }
}
