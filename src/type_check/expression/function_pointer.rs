use {
    crate::{
        bail,
        definitions::{FunctionDefinition, SubstitutionContext},
        error::{Error, ErrorId, Result, WithErrSpan},
        type_::Type,
        type_check::context::AnalysisContext,
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::Ident,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionPointerExpression {
    pub definition: FunctionDefinition,
    /// The method name, when this callable came from method-call syntax.
    ///
    /// Only used to turn a substitution failure into a diagnostic that names the method.
    pub method: Option<Ident>,
    pub span: Span,
}

impl FunctionPointerExpression {
    pub fn new(definition: FunctionDefinition, span: &Span) -> Self {
        Self {
            definition,
            method: None,
            span: span.clone(),
        }
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        println!(
            "ok0 FunctionPointerExpression resolve: context.current_type_substitutions = {:?}",
            context.current_type_substitutions
        );
        self.definition = self
            .definition
            .substitute_params(context.substitution(context.current_type_substitutions))
            .or_err_span(&self.span)
            .map_err(|err| {
                if let Some(method) = &self.method {
                    let Some(first_arg) = self.definition.fn_type().arguments().first() else {
                        return Error::new_spanless(
                            ErrorId::Internal,
                            "missing first argument for method",
                            crate::ErrorLevel::Detailed,
                        );
                    };
                    Error::new(
                        ErrorId::MethodTraitBoundNotSatisfied,
                        method,
                        format!(
                            "the method `{}` exists for {}, \
                            but its trait bounds were not satisfied",
                            method,
                            first_arg.description_for_error(),
                        ),
                        "method cannot be called due to unsatisfied trait bounds",
                        context.error_level,
                    )
                    .with_details(err.details())
                } else {
                    err
                }
            })?;
        println!("ok0a FunctionPointerExpression resolve: substitution success");

        context.equalize_types(
            &Type::Fn(self.definition.fn_type().clone()),
            &self.span,
            self_type,
            None,
        )?;

        if context.ensure_full_resolution {
            for (param, value) in self.definition.params().pairs() {
                if value.has_unknowns() {
                    let fn_text = if self.definition.has_receiver_argument() {
                        "method"
                    } else {
                        "associated function"
                    };
                    let message = if value.as_type().is_some_and(|t| t.is_unknown())
                        || value.to_param().is_some()
                    {
                        format!(
                            "cannot infer {} of this {}",
                            param.description_for_error(),
                            fn_text,
                        )
                    } else {
                        format!(
                            "cannot fully infer type `{}` of the {} of this {}",
                            value,
                            param.description_for_error(),
                            fn_text,
                        )
                    };
                    bail!(
                        Error::new(
                            ErrorId::CannotInferType,
                            &self.span,
                            message,
                            "unknown type",
                            context.error_level
                        )
                        .with_detail(
                            param.ident(),
                            format!("{} defined here", param.kind_for_error()),
                        )
                    );
                }
            }

            if let Some(generics) = self.definition.impl_or_trait_params() {
                for (param, value) in generics.pairs() {
                    let impl_or_trait_text = if self.definition.implementation().is_trait_default()
                    {
                        "trait"
                    } else {
                        "impl block"
                    };
                    let fn_text = if self.definition.has_receiver_argument() {
                        "method"
                    } else {
                        "associated function"
                    };
                    if value.has_unknowns() {
                        let message = if value.as_type().is_some_and(|t| t.is_unknown())
                            || value.to_param().is_some()
                        {
                            format!(
                                "cannot infer {} of the {} containing this {}",
                                param.description_for_error(),
                                impl_or_trait_text,
                                fn_text,
                            )
                        } else {
                            format!(
                                "cannot fully infer type `{}` of the {} of the {} containing this {}",
                                value,
                                param.description_for_error(),
                                impl_or_trait_text,
                                fn_text,
                            )
                        };
                        bail!(
                            Error::new(
                                ErrorId::CannotInferType,
                                &self.span,
                                message,
                                "unknown type",
                                context.error_level
                            )
                            .with_detail(
                                param.ident(),
                                format!("{} defined here", param.kind_for_error()),
                            )
                        );
                    }
                }
            }
        }

        Ok(())
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            definition: self.definition.substitute_params(context)?,
            method: self.method.clone(),
            span: self.span.clone(),
        })
    }
}
