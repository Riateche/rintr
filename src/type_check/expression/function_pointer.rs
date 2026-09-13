use {
    crate::{
        bail,
        definitions::{FunctionDefinition, ParamMapping},
        error::{Error, ErrorId, ErrorLevel, Result, WithErrSpan},
        packages::Definitions,
        type_::Type,
        type_check::{context::AnalysisContext, expression::unary::SynExprUnary},
    },
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::borrow::Cow,
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynExprFunctionPointer {
    Path(syn::ExprPath),
    MethodCall(syn::ExprMethodCall),
    Binary(syn::ExprBinary),
    Unary(SynExprUnary),
    Index(syn::ExprIndex),
}

impl SynExprFunctionPointer {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynExprFunctionPointer::Path(expr) => expr.span(),
            SynExprFunctionPointer::MethodCall(expr) => expr.span(),
            SynExprFunctionPointer::Binary(expr) => expr.span(),
            SynExprFunctionPointer::Unary(expr) => expr.span(),
            SynExprFunctionPointer::Index(expr) => expr.span(),
        }
    }

    pub fn as_method_call(&self) -> Option<&syn::ExprMethodCall> {
        if let Self::MethodCall(v) = self {
            Some(v)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionPointerExpression {
    pub definition: FunctionDefinition,
    pub syn_repr: SynExprFunctionPointer,
}

impl FunctionPointerExpression {
    pub fn new(
        definition: FunctionDefinition,
        syn_repr: impl Into<SynExprFunctionPointer>,
    ) -> Self {
        Self {
            definition,
            syn_repr: syn_repr.into(),
        }
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        self.definition = self
            .definition
            .substitute_params(
                context.interpreter,
                context.current_type_substitutions,
                None,
                context.error_level,
            )
            .or_err_span(&self.syn_repr.span())
            .map_err(|err| {
                if let Some(syn_method) = self.syn_repr.as_method_call() {
                    let Some(first_arg) = self.definition.fn_type().arguments().first() else {
                        return Error::new_spanless(
                            ErrorId::Internal,
                            "missing first argument for method",
                            crate::ErrorLevel::Detailed,
                        );
                    };
                    Error::new(
                        ErrorId::MethodTraitBoundNotSatisfied,
                        &syn_method.method,
                        format!(
                            "the method `{}` exists for {}, \
                            but its trait bounds were not satisfied",
                            &syn_method.method,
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

        context.equalize_types(
            &Type::Fn(self.definition.fn_type().clone()),
            &self.syn_repr.span(),
            self_type,
            None,
        )?;

        if context.ensure_full_resolution {
            for (param, value) in self.definition.params().pairs() {
                if value.has_unknowns(context.known_params) {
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
                            &self.syn_repr.span(),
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
                    if value.has_unknowns(context.known_params) {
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
                                &self.syn_repr.span(),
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

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            definition: self
                .definition
                .substitute_params(context, mapping, None, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
