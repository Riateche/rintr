use {
    crate::{
        definitions::ParamMapping,
        error::{ErrorLevel, Result, ResultCollector, WithErrSpan},
        packages::Definitions,
        type_::{FloatType, IntegerType, NumericType, Type},
        type_check::{context::AnalysisContext, literal::Literal},
    },
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiteralExpression {
    pub literal: Literal,
    pub syn_repr: syn::ExprLit,
}

impl LiteralExpression {
    pub fn new(syn_repr: syn::ExprLit, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            literal: Literal::new(syn_repr.lit.clone(), context)?,
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        if let Some(new_type) = results.add_value(
            self.literal
                .type_
                .substitute_params(
                    context.interpreter,
                    context.current_type_substitutions,
                    context.error_level,
                )
                .or_err_span(&self.syn_repr.span()),
        ) {
            self.literal.type_ = new_type;
        }
        if context.strength == 3 {
            if let Type::Numeric(numeric) = &self.literal.type_ {
                let fallback = if numeric.is_unknown_integer() {
                    Some(Type::Numeric(NumericType::Integer(IntegerType::I32)))
                } else if numeric.is_unknown_float() {
                    Some(Type::Numeric(NumericType::Float(FloatType::F64)))
                } else {
                    None
                };
                if let Some(fallback) = fallback {
                    results.add(context.equalize_types(
                        &self.literal.type_,
                        self.literal.syn_repr.span(),
                        &fallback,
                        None,
                    ));
                }
            }
        }
        // TODO: validate type after substitution
        results.add(context.equalize_types(
            &self.literal.type_,
            self.literal.syn_repr.span(),
            self_type,
            None,
        ));
        results.into()
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            literal: self
                .literal
                .substitute_params(context, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
