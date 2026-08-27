use {
    crate::{
        analysis::{
            context::AnalysisContext, expression::Expression, member_text,
            missing_fields_error_text,
        },
        bail,
        context::InterpreterContext,
        definitions::{FieldDefinition, FieldsDefinitionKind, StructOrVariantDefinition},
        ensure,
        error::{Context, Error, ErrorId, ErrorLevel, Result, ResultCollector},
        execution::{ExecutionContext, ExpressionOutput, ExpressionOutput2},
        pass_control_flow, pass_control_flow2,
        path_resolver::{PathContext, resolve_path_as_struct_variant_or_union},
        type_::Type,
        value::{EnumValue, FieldsValueKind, StructValue, ValueBox},
    },
    cadd::convert::IntoType,
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::collections::HashMap,
    syn::{Ident, spanned::Spanned},
};

/// Field of `definition` that `member` refers to, if any.
fn field_definition<'a>(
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldValue {
    pub value: Box<Expression>,
    pub syn_repr: syn::FieldValue,
}

impl FieldValue {
    pub fn new(syn_repr: syn::FieldValue, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            value: Box::new(Expression::new(syn_repr.expr.clone(), context)?),
            syn_repr,
        })
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            value: Box::new(
                self.value
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            syn_repr: self.syn_repr.clone(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructOrVariantExpression {
    pub definition: StructOrVariantDefinition,
    pub fields: Vec<FieldValue>,
    pub rest: Option<Box<Expression>>,
    pub syn_repr: syn::ExprStruct,
}

impl StructOrVariantExpression {
    pub fn new(syn_repr: syn::ExprStruct, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let definition = resolve_path_as_struct_variant_or_union(
            context.interpreter,
            &context.scope_path,
            syn_repr.qself.as_ref(),
            &syn_repr.path,
            PathContext::Regular,
            context.error_level,
        )?;

        let mapping = context.insert_unknowns_mapping(definition.type_params());
        let definition = definition.substitute_params(
            context.interpreter,
            &syn_repr.span(),
            &mapping,
            context.error_level,
        )?;

        Ok(Self {
            definition,
            fields: syn_repr
                .fields
                .iter()
                .map(|element| FieldValue::new(element.clone(), context))
                .collect::<Result<_>>()?,
            rest: syn_repr
                .rest
                .as_ref()
                .map(|expr| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let definition = results.add_value(self.definition.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        ));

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
                &self.syn_repr.span(),
                self_type,
                None,
            ));
            results.add(self.check_fields(context));
            for field in &self.fields {
                let Some(field_definition) =
                    field_definition(self.definition.fields(), &field.syn_repr.member)
                else {
                    // Already reported by `check_fields`.
                    continue;
                };
                results.add(context.equalize_types(
                    &field.value.type_,
                    &field.value.syn_repr.span(),
                    field_definition.type_(),
                    Some(field_definition.span()),
                ));
            }
        }
        results.into()
    }

    /// Check that the initializer names each field of the definition exactly once, and
    /// names nothing else.
    fn check_fields(&self, context: &AnalysisContext<'_>) -> Result<()> {
        let mut seen = Vec::new();
        for field in &self.fields {
            let member = &field.syn_repr.member;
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
                &self.syn_repr.path,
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

    /// How the old executor named the type in these errors: by its own name, not its
    /// full path.
    fn error_text(&self) -> String {
        match &self.definition {
            StructOrVariantDefinition::Struct(definition) => {
                format!("struct `{}`", definition.ident())
            }
            StructOrVariantDefinition::Variant(definition) => format!(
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

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let mut named = HashMap::new();
        let mut unnamed = Vec::new();
        for field in &self.fields {
            let definition = field_definition(self.definition.fields(), &field.syn_repr.member)
                .context(context.error_level, "unknown field in struct expression")?;
            let ident = definition.ident().cloned();
            let index = definition.index();
            let value = pass_control_flow!(field.value.execute(context)?);
            match ident {
                Some(ident) => {
                    named.insert(ident, value);
                }
                None => unnamed.push((index, value)),
            }
        }

        let fields = match self.definition.fields() {
            FieldsDefinitionKind::Named(_) => FieldsValueKind::Named(named),
            FieldsDefinitionKind::Unnamed(_) => {
                // Fields may be written in any order, but the value holds them in
                // declaration order.
                unnamed.sort_by_key(|(index, _)| *index);
                FieldsValueKind::Unnamed(unnamed.into_iter().map(|(_, value)| value).collect())
            }
            FieldsDefinitionKind::Unit => FieldsValueKind::Unit,
        };

        let value = match &self.definition {
            StructOrVariantDefinition::Struct(definition) => {
                ValueBox::new(StructValue::new_validated(definition.clone(), fields))
            }
            StructOrVariantDefinition::Variant(definition) => {
                ValueBox::new(EnumValue::new_validated(definition.clone(), fields))
            }
        };
        Ok(ExpressionOutput::Value(value))
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        let mut field_values = IndexMap::new();
        for field in &self.fields {
            let definition = field_definition(self.definition.fields(), &field.syn_repr.member)
                .context(context.error_level, "unknown field in struct expression")?;
            let index = definition.index();
            let value = pass_control_flow2!(field.value.execute2(context)?);
            field_values.insert(index, value);
        }
        let output = context.self_stack_memory()?;
        let mut pos = 0;
        match &self.definition {
            StructOrVariantDefinition::Struct(_) => {}
            StructOrVariantDefinition::Variant(definition) => {
                let byte_size = definition.discriminant().byte_size();
                output
                    .slice(pos..pos + byte_size)?
                    .store_value(&definition.discriminant())?;
                pos += byte_size;
            }
        }
        for value in field_values.values() {
            output.slice(pos..pos + value.len())?.set_from(value)?;
            pos += value.len();
        }
        ensure!(
            pos == output.len(),
            ErrorLevel::Detailed,
            "struct/variant constructor len mismatch"
        );
        Ok(ExpressionOutput2::Value(output))
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            definition: self
                .definition
                .substitute_params(context, span, mapping, error_level)?,
            fields: self
                .fields
                .iter()
                .map(|field| field.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            rest: self
                .rest
                .as_ref()
                .map(|rest| rest.substitute_params(context, span, mapping, error_level))
                .transpose()?
                .map(Box::new),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
