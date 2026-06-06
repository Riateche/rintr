use {
    crate::{
        context::InterpreterContext,
        error::{Error, ErrorId, unsupported},
        executor::execute_expression,
        name_resolver::{ResolvedPath, resolve_path},
        scope::ScopePath,
        struct_::{FieldsDefinitionKind, FieldsValueKind, StructValue},
        type_::Type,
        value::ValueBox,
    },
    cadd::convert::IntoType,
    itertools::Itertools,
    std::{
        collections::{BTreeMap, HashMap},
        fmt::Display,
    },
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

pub fn execute_struct_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprStruct,
) -> anyhow::Result<ValueBox> {
    if let Some(qself) = &expr.qself {
        return Err(unsupported(qself, "qualified type path").into());
    }
    let path = resolve_path(context, scope_path, &expr.path)?;
    let struct_ = match path {
        ResolvedPath::Type {
            type_: Type::Struct(struct_),
            ..
        } => struct_.clone(),
        _ => {
            return Err(Error::single(
                ErrorId::ExpectedStructLike,
                &expr.path,
                format!(
                    "expected struct, variant or union type, found {}",
                    path.description_for_error()
                ),
                "not a struct, variant or union type".into(),
            )
            .into());
        }
    };
    let fields = match struct_.fields() {
        FieldsDefinitionKind::Named {
            by_name: field_definitions,
            ..
        } => {
            let mut values = HashMap::new();
            for field in &expr.fields {
                match &field.member {
                    syn::Member::Named(ident) => {
                        let ident_str = ident.into();
                        let Some(field_definition) = field_definitions.get(&ident_str) else {
                            return Err(Error::single(
                                ErrorId::NoSuchField,
                                ident,
                                format!(
                                    "struct `{}` has no field named `{}`",
                                    struct_.ident(),
                                    ident
                                ),
                                "no such field".into(),
                            )
                            .into());
                        };

                        let value = execute_expression(context, scope_path, &field.expr)?;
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
                                "expected named fields for struct `{}`, provided number `{}`",
                                struct_.ident(),
                                index.index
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
                    .filter(|key| !values.contains_key(key))
                    .collect_vec();
                return Err(Error::single(
                    ErrorId::MissingField,
                    &expr.path,
                    format!(
                        "missing {} in initializer of `{}`",
                        missing_fields_error_text(&missing),
                        struct_.ident(),
                    ),
                    "missing fields".into(),
                )
                .into());
            }

            FieldsValueKind::Named(values)
        }
        FieldsDefinitionKind::Unnamed(field_definitions) => {
            // Use `BTreeMap` for ordering by index.
            let mut values = BTreeMap::new();
            for field in &expr.fields {
                match &field.member {
                    syn::Member::Named(ident) => {
                        return Err(Error::single(
                            ErrorId::FieldsKindMismatch,
                            ident,
                            format!(
                                "expected unnamed fields for struct `{}`, provided `{}`",
                                struct_.ident(),
                                ident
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
                                format!(
                                    "struct `{}` has no field `{}`",
                                    struct_.ident(),
                                    index.index
                                ),
                                "no such field".into(),
                            )
                            .into());
                        };

                        let value = execute_expression(context, scope_path, &field.expr)?;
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
                        "missing {} in initializer of `{}`",
                        missing_fields_error_text(&missing),
                        struct_.ident(),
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
                        "expected no fields for struct `{}`, provided `{}`",
                        struct_.ident(),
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

    let value = StructValue::new_validated(struct_, fields);
    Ok(ValueBox::new(value))
}
