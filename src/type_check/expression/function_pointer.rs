use {
    crate::{
        bail,
        definitions::{FunctionDefinition, SubstitutionContext},
        error::{Error, ErrorId, ErrorLevel, Result, WithErrSpan},
        packages::TraitRequest,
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

        context.equalize_types(
            &Type::Fn(self.definition.fn_type().clone()),
            &self.span,
            self_type,
            None,
        )?;
        self.infer_trait_params_from_impl(context)?;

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

    /// Infer a trait argument that the method's signature does not mention from the one impl
    /// that can apply.
    ///
    /// When `Self` is concrete, `FunctionDefinition::trait_default_to_concrete` swaps in that
    /// impl's method, which takes the open argument with it. With a generic `Self` the swap
    /// waits for the call site's instantiation, so the impl is only consulted here, for
    /// inference: `Vec<T, A>::extend_from_slice` calls `SpecExtend<_, slice::Iter<'_, T>>`,
    /// and only `impl SpecExtend<&'a T, slice::Iter<'a, T>>` and its siblings for `&'a T`
    /// apply -- the strict search rules out the `I: Iterator<Item = T>` ones, which a bound
    /// taken on faith would have kept.
    fn infer_trait_params_from_impl(&self, context: &mut AnalysisContext<'_>) -> Result<()> {
        let definition = &self.definition;
        if !definition.implementation().is_trait_default() {
            return Ok(());
        }
        let (Some(self_type), Some(trait_instance)) =
            (definition.self_type(), definition.trait_instance())
        else {
            return Ok(());
        };
        if !self_type.has_params()
            || self_type.has_unknowns()
            || self_type.is_dyn()
            || !trait_instance.has_unknowns()
        {
            return Ok(());
        }
        // An error only means the search could not settle anything yet.
        let Ok(candidates) = context.definitions.with_strict_bounds().trait_impls(
            self_type,
            TraitRequest::Instance(trait_instance),
            context.knowns,
            ErrorLevel::Minimal,
        ) else {
            return Ok(());
        };
        // Every candidate that is left has to agree. Specialization keeps several around --
        // `SpecExtend` has a `default` impl next to the specialized ones -- but they all
        // name the same trait arguments, and those are what is being inferred.
        let Some((first, rest)) = candidates.split_first() else {
            return Ok(());
        };
        let provided = first.trait_instance().params();
        if rest
            .iter()
            .any(|candidate| candidate.trait_instance().params() != provided)
        {
            return Ok(());
        }
        for (expected, provided) in trait_instance.params().iter().zip(provided) {
            if let (Some(expected), Some(provided)) = (expected.as_type(), provided.as_type())
                && expected.has_unknowns()
            {
                context.equalize_types(expected, &self.span, provided, None)?;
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
