use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, ResultCollector, WithErrSpan},
        type_::{FloatType, IntegerType, NumericType, Type},
        type_check::{context::AnalysisContext, literal::Literal},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct LiteralExpression {
    pub literal: Literal,
    pub span: Span,
}

impl LiteralExpression {
    pub fn new(span: &Span, lit: &syn::Lit, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            literal: Literal::new(lit.clone(), context)?,
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        if let Some(new_type) = results.add_value(
            self.literal
                .type_
                .substitute_params(context.substitution(context.current_type_substitutions))
                .or_err_span(&self.span),
        ) {
            self.literal.type_ = new_type;
        }
        if context.strength == 3 && !context.defer_numeric_fallback {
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

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            literal: self.literal.substitute_params(context)?,
            span: self.span.clone(),
        })
    }
}
