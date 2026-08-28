use {
    crate::{
        analysis::{context::AnalysisContext, expression::Expression, member_text},
        bail,
        context::InterpreterContext,
        definitions::{FieldsDefinitionKind, StructDefinition},
        error::{Context, Error, ErrorId, ErrorLevel, Result, ResultCollector},
        execution::{ExecutionContext, ExpressionOutput, ExpressionOutput2},
        pass_control_flow, pass_control_flow2,
        type_::{TupleType, Type},
        value::{FieldsValueKind, StructValue, TupleValue, Value, ValueBox},
    },
    cadd::convert::IntoType,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FieldAccessKind {
    Struct(StructDefinition),
    Tuple(TupleType),
}

impl FieldAccessKind {
    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(match self {
            FieldAccessKind::Struct(definition) => FieldAccessKind::Struct(
                definition.substitute_params(context, span, mapping, error_level)?,
            ),
            FieldAccessKind::Tuple(type_) => FieldAccessKind::Tuple(type_.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldAccessExpression {
    // from syn_repr: member
    pub kind: Option<FieldAccessKind>,
    /// How many references the base has to be dereferenced through to reach the value
    /// holding the field.
    pub base: Box<Expression>,
    pub syn_repr: syn::ExprField,
}

impl FieldAccessExpression {
    pub fn new(syn_repr: syn::ExprField, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new((*syn_repr.base).clone(), context)?),
            kind: None,
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.base.resolve(context));
        // Field access auto-dereferences, so look past any references the base is
        // wrapped in and remember how many, so that execution can unwrap the same
        // number of them.
        while self.base.type_().is_ref_or_ref_mut() {
            *self.base = Expression::new_dereference((*self.base).clone())?;
        }
        let field_type = match self.base.type_() {
            Type::Struct(type_) => {
                let definition = results.add_value(type_.struct_definition(
                    context.interpreter,
                    &self.syn_repr.base.span(),
                    context.error_level,
                ));
                let Some(definition) = definition else {
                    return results.into();
                };
                self.kind = Some(FieldAccessKind::Struct(definition.clone()));
                match definition.fields() {
                    FieldsDefinitionKind::Named(fields) => match &self.syn_repr.member {
                        syn::Member::Named(ident) => {
                            fields.get(ident).map(|field| field.type_().clone())
                        }
                        syn::Member::Unnamed(_) => None,
                    },
                    FieldsDefinitionKind::Unnamed(fields) => match &self.syn_repr.member {
                        syn::Member::Named(_) => None,
                        syn::Member::Unnamed(index) => index
                            .index
                            .try_into_type::<usize>()
                            .ok()
                            .and_then(|index| fields.get(index))
                            .map(|field| field.type_().clone()),
                    },
                    FieldsDefinitionKind::Unit => None,
                }
            }
            Type::Tuple(type_) => {
                self.kind = Some(FieldAccessKind::Tuple(type_.clone()));
                match &self.syn_repr.member {
                    syn::Member::Named(_) => None,
                    syn::Member::Unnamed(index) => index
                        .index
                        .try_into_type::<usize>()
                        .ok()
                        .and_then(|index| type_.fields().get(index).cloned()),
                }
            }
            Type::Unknown(_) => return results.into(),
            _ => {
                results.add(Err(Error::new(
                    ErrorId::ExpectedStruct,
                    &self.syn_repr.base,
                    format!("{} doesn't have fields", self.base.type_()),
                    "invalid field access",
                    context.error_level,
                )));
                return results.into();
            }
        };

        let Some(field_type) = field_type else {
            results.add(Err(Error::new(
                ErrorId::UnresolvedName,
                &self.syn_repr.base,
                format!(
                    "no field `{}` on {}",
                    member_text(&self.syn_repr.member),
                    self.base.type_().description_for_error(),
                ),
                "unknown field",
                context.error_level,
            )));
            return results.into();
        };

        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &field_type, None));
        results.into()
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let base = pass_control_flow!(self.base.execute(context)?);
        let base = base.try_write(&self.syn_repr.base)?;

        // Analysis recorded whether the base is behind references; field access looks
        // through them.
        let base: &dyn Value = &**base;

        let fields = if let Some(base) = base.downcast_ref::<StructValue>() {
            base.fields()
        } else if let Some(base) = base.downcast_ref::<TupleValue>() {
            return tuple_field(base, &self.syn_repr, context);
        } else {
            bail!(Error::new(
                ErrorId::ExpectedStruct,
                &self.syn_repr.base,
                format!("{} doesn't have fields", self.base.type_()),
                "invalid field access",
                context.error_level,
            ));
        };

        let value = match (fields, &self.syn_repr.member) {
            (FieldsValueKind::Named(fields), syn::Member::Named(ident)) => fields.get(ident),
            (FieldsValueKind::Unnamed(fields), syn::Member::Unnamed(index)) => index
                .index
                .try_into_type::<usize>()
                .ok()
                .and_then(|index| fields.get(index)),
            _ => None,
        };
        // TODO: pass by value or by reference?
        let value = value
            .map(ValueBox::clone_handle)
            .context(context.error_level, "missing value for field")?;
        Ok(ExpressionOutput::Value(value))
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        let base = pass_control_flow2!(self.base.execute2(context)?);
        let kind = self
            .kind
            .as_ref()
            .context(ErrorLevel::Detailed, "unresolved field access kind")?;
        let field_size = context
            .self_type
            .context(context.error_level, "missing self_type")?
            .byte_size(context.interpreter, &self.syn_repr.span())?;
        let offset = match kind {
            FieldAccessKind::Struct(definition) => {
                definition.field_offset(&self.syn_repr.member, context.interpreter)?
            }
            FieldAccessKind::Tuple(type_) => {
                type_.field_offset(&self.syn_repr.member, context.interpreter)?
            }
        };
        println!("ok1 field access, base len = {}", base.len());
        println!("offset = {offset}, field_size = {field_size}");
        let value = base
            .slice(offset..offset + field_size)
            .map_err(|err| err.with_span(&self.syn_repr))?;
        Ok(ExpressionOutput2::Value(value))
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            kind: self
                .kind
                .as_ref()
                .map(|kind| kind.substitute_params(context, span, mapping, error_level))
                .transpose()?,
            base: Box::new(
                self.base
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            syn_repr: self.syn_repr.clone(),
        })
    }
}

/// Field of a tuple value, which has no definition to consult.
fn tuple_field(
    base: &TupleValue,
    syn_repr: &syn::ExprField,
    context: &ExecutionContext<'_, '_>,
) -> Result<ExpressionOutput> {
    let syn::Member::Unnamed(index) = &syn_repr.member else {
        bail!(Error::new(
            ErrorId::UnresolvedName,
            &syn_repr.base,
            "a tuple has no named fields",
            "unknown field",
            context.error_level,
        ));
    };
    let value = index
        .index
        .try_into_type::<usize>()
        .ok()
        .and_then(|index| base.fields().get(index))
        .map(ValueBox::clone_handle)
        .context(context.error_level, "missing value for tuple field")?;
    Ok(ExpressionOutput::Value(value))
}
