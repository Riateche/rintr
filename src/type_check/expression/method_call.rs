use {
    crate::{
        definitions::{MethodDefinition, ParamMapping, ParameterValue, SubstitutionContext},
        error::{Result, WithErrSpan},
        infer::values_have_regions,
        path_resolver::{
            Defaults, LifetimeParseMode, PathContext, ResolutionContext, parse_param_values,
        },
        scoped,
        type_::TypeParseContext,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::{Ident, spanned::Spanned},
};

// Temporary representation, should be promoted to `CallExpression`.
//
// The turbofish arguments are deliberately not interpreted here: whether a given argument
// is a type or a const value depends on the declaration it is matched against, and the
// method is only known once the receiver type has been inferred. `promote` evaluates them.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct MethodCallExpression {
    pub receiver: Box<Expression>,
    pub arguments: Vec<Expression>,
    pub method: Ident,
    pub turbofish: Option<syn::AngleBracketedGenericArguments>,
    pub span: Span,
}

impl MethodCallExpression {
    pub fn new(
        span: &Span,
        method: &Ident,
        turbofish: Option<&syn::AngleBracketedGenericArguments>,
        receiver: &scoped::Expr,
        arguments: &[scoped::Expr],
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            receiver: Box::new(Expression::new(receiver, context)?),
            arguments: arguments
                .iter()
                .map(|element| Expression::new(element, context))
                .collect::<Result<_>>()?,
            method: method.clone(),
            turbofish: turbofish.cloned(),
            span: span.clone(),
        })
    }

    /// Bind the turbofish arguments to the method's own generic parameters.
    ///
    /// Arguments are matched against the declaration positionally, so this can only run
    /// once the method is resolved. A parameter given `_` is left out of the mapping and
    /// inferred like an omitted one.
    ///
    /// The arguments come back as well if one is written with a lifetime, which the
    /// method the mapping is applied to does not keep.
    pub(super) fn explicit_param_mapping(
        &self,
        method: &MethodDefinition,
        turbofish: &syn::AngleBracketedGenericArguments,
        context: &mut AnalysisContext<'_>,
    ) -> Result<(ParamMapping, Option<Vec<ParameterValue>>)> {
        let params = method.as_function().params();
        let values = parse_param_values(
            ResolutionContext {
                definitions: context.definitions,
                scope_path: &context.scope_path,
                knowns: context.knowns,
                error_level: context.error_level,
            },
            PathContext::Regular,
            &mut TypeParseContext::with_unknowns(context.unknown_factory),
            params.params(),
            // A method declares no defaults.
            Defaults::None,
            LifetimeParseMode::KeepIfComplete,
            turbofish,
        )
        .or_err_span(&turbofish.span())?;

        let mut mapping = ParamMapping::new();
        for (param, value) in params.params().iter().zip(&values) {
            // Left for inference, by a `_` or by not being written.
            if value.is_infer() || value.is_param(param) {
                continue;
            }
            mapping.insert_param_mapping(param.clone(), value.clone());
        }
        let written = values_have_regions(&values).then_some(values);
        Ok((mapping, written))
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            receiver: Box::new(self.receiver.substitute_params(context)?),
            arguments: self
                .arguments
                .iter()
                .map(|argument| argument.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            method: self.method.clone(),
            turbofish: self.turbofish.clone(),
            span: self.span.clone(),
        })
    }
}
