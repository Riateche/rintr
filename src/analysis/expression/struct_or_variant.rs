use {
    crate::{
        analysis::{
            StructOrVariantDefinition, expression::Expression, function::FunctionAnalysisContext,
        },
        context::InterpreterContext,
        error::{ErrorLevel, Result, ResultCollector},
        name_resolver::{PathContext, resolve_path_as_struct_variant_or_union},
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldValue {
    pub value: Box<Expression>,
    pub syn_repr: syn::FieldValue,
}

impl FieldValue {
    pub fn new(
        syn_repr: syn::FieldValue,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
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
    pub fn new(
        syn_repr: syn::ExprStruct,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        let resolved = resolve_path_as_struct_variant_or_union(
            context.interpreter,
            context.binding_frames,
            &context.scope_path,
            syn_repr.qself.as_ref(),
            &syn_repr.path,
            PathContext::Declaration,
            context.error_level,
        )?;

        // TODO: make this conversion in name resolver
        let definition: StructOrVariantDefinition = match resolved {
            crate::name_resolver::StructVariantOrUnion::Struct(type_) => type_
                .struct_definition(
                    context.interpreter,
                    &syn_repr.path.span(),
                    context.error_level,
                )?
                .into(),
            crate::name_resolver::StructVariantOrUnion::EnumVariant(item) => item
                .type_
                .enum_definition(
                    context.interpreter,
                    &syn_repr.path.span(),
                    context.error_level,
                )?
                .variant(item.item.ident())?
                .into(),
        };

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

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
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
        }
        results.into()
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
