use {
    crate::{
        Error, ErrorId, bail,
        definitions::{MethodDefinition, ParamMapping, SubstitutionContext},
        error::{Context, ErrorLevel, Result, ResultCollector, VecErrorDetailExt, WithErrSpan},
        packages::find_matching_method,
        path_resolver::{PathContext, ResolutionContext, parse_param_values},
        scoped,
        type_::{RefType, Type},
        type_check::{
            context::AnalysisContext,
            expression::{
                CallExpression, Expression,
                deref::{
                    DerefPurpose, MAX_AUTODEREF_STEPS, TypeDerefInfo, deref_lookup,
                    deref_step_to_expression,
                },
            },
        },
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::iter::once,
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

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, _self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        results.add(self.receiver.resolve(context));
        for argument in &mut self.arguments {
            results.add(argument.resolve(context));
        }
        results.into()
    }

    fn find_method(
        &self,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Option<(Expression, Type, MethodDefinition)>> {
        if self.receiver.type_.has_inference_variables() && context.strength < 4 {
            // Searching for the method now would match it against a type we haven't
            // inferred yet and bind the call to whatever turned up. Wait for the
            // receiver instead; if it never resolves, that is the error to report.
            return Ok(None);
        }

        let span = self.receiver.span.clone();
        let mut error_details = Vec::new();
        let mut reported_error = false;
        let mut current = self.receiver.type_.clone();

        for depth in 0..MAX_AUTODEREF_STEPS {
            let autorefs: &[Option<bool>] =
                if depth == 0 || context.definitions.is_copy(&current, context.knowns) {
                    &[None, Some(false), Some(true)]
                } else {
                    // Cannot move out of a place behind a reference: a `self` method is only
                    // reachable through a dereference by copying the value out, which is what
                    // Rust allows for a `Copy` type and rejects for every other one.
                    &[Some(false), Some(true)]
                };
            for autoref in autorefs.iter().copied() {
                let receiver_type = match autoref {
                    None => current.clone(),
                    Some(is_mutable) => RefType::new(current.clone(), is_mutable).into(),
                };
                let method = match find_matching_method(
                    // Whether this step's candidate applies is decided here and never
                    // revisited: the walk moves on to the next autoref or deref either way.
                    // So a `where` clause has to be decided rather than taken on faith --
                    // otherwise `(&mut [T]).len()` binds to `ExactSizeIterator::len`, which
                    // `[T]: ExactSizeIterator` would have ruled out, instead of derefing to
                    // the inherent `[T]::len`.
                    context.definitions.with_strict_bounds(),
                    &context.scope_path,
                    &receiver_type,
                    &self.method,
                    context.knowns,
                    context.unknown_factory,
                    context.error_level,
                ) {
                    Ok(method) => method,
                    Err(err) => {
                        if !reported_error {
                            error_details.extend_from_slice(err.details());
                            reported_error = true;
                        } else {
                            // Skip repeating "no such item" detail.
                            error_details.add_details_filtering_first(
                                context.error_level,
                                &err,
                                ErrorId::AssociatedItemNotFound,
                            );
                        }
                        continue;
                    }
                };
                let receiver = self.adjusted_receiver(context, depth, autoref, &span)?;
                return Ok(Some((receiver, receiver_type, method)));
            }

            // No method for current type. Dereference once more and look again. The steps are
            // taken with `Deref` here because the search only needs the types; whether
            // the chain actually goes through `DerefMut` is settled once a method is
            // picked, by `adjusted_receiver`.
            match deref_lookup(context, &current, false, DerefPurpose::Auto, &span)? {
                TypeDerefInfo::Step(step) => current = step.target,
                TypeDerefInfo::Unknown | TypeDerefInfo::NoDeref | TypeDerefInfo::NoDerefMut => {
                    break;
                }
            }
        }

        Err(Error::from_details(error_details))
    }

    /// Create the expression for the receiver argument.
    /// It derefs `depth` times, then optionally takes a reference with the specified mutability.
    fn adjusted_receiver(
        &self,
        context: &mut AnalysisContext<'_>,
        depth: usize,
        autoref: Option<bool>,
        span: &Span,
    ) -> Result<Expression> {
        let mutable = autoref == Some(true);
        let mut receiver = (*self.receiver).clone();
        if mutable {
            // Handing the method a `&mut` writes through the receiver, so a deref on the
            // way to it needs `DerefMut` too.
            receiver.mark_mutable_place();
        }
        for _ in 0..depth {
            let TypeDerefInfo::Step(step) =
                deref_lookup(context, &receiver.type_, mutable, DerefPurpose::Auto, span)?
            else {
                bail!(Error::new(
                    ErrorId::DerefMutFailed,
                    span,
                    format!(
                        "{} cannot be dereferenced as mutable",
                        receiver.type_.description_for_error()
                    ),
                    "`DerefMut` is not implemented",
                    context.error_level,
                ));
            };
            receiver = deref_step_to_expression(
                context,
                receiver,
                &step,
                mutable,
                &self.receiver.span.clone(),
            )?;
        }
        Ok(match autoref {
            None => receiver,
            Some(is_mutable) => Expression::new_reference(receiver, is_mutable),
        })
    }

    /// Bind the turbofish arguments to the method's own generic parameters.
    ///
    /// Arguments are matched against the declaration positionally, so this can only run
    /// once the method is resolved. A parameter given `_` is left out of the mapping and
    /// inferred like an omitted one.
    pub(super) fn explicit_param_mapping(
        &self,
        method: &MethodDefinition,
        turbofish: &syn::AngleBracketedGenericArguments,
        context: &mut AnalysisContext<'_>,
    ) -> Result<ParamMapping> {
        let params = method.as_function().params();
        let values = parse_param_values(
            ResolutionContext {
                definitions: context.definitions,
                scope_path: &context.scope_path,
                knowns: context.knowns,
                error_level: context.error_level,
            },
            PathContext::Regular,
            Some(context.unknown_factory),
            params.params(),
            turbofish,
        )
        .or_err_span(&turbofish.span())?;

        let mut mapping = ParamMapping::new();
        for (param, value) in params.params().iter().zip(&values) {
            if value.is_infer() {
                continue;
            }
            mapping.insert_param_mapping(param.clone(), value.clone());
        }
        Ok(mapping)
    }

    pub fn promote(&self, context: &mut AnalysisContext<'_>) -> Result<Option<CallExpression>> {
        let Some((receiver_expr, receiver_type, method)) = self.find_method(context)? else {
            if context.ensure_full_resolution {
                bail!(Error::new(
                    ErrorId::UnresolvedMethod,
                    &self.method,
                    "unresolved method",
                    "not found",
                    context.error_level
                ));
            }
            return Ok(None);
        };

        let mapping =
            context.insert_unknowns_mapping(method.as_function().impl_or_trait_params().context(
                ErrorLevel::Detailed,
                "missing impl or trait generics for method",
            )?);
        let mut method = method
            .substitute_params(context.substitution(&mapping))
            .or_err_span(self.method.span())?;
        if let Some(turbofish) = &self.turbofish
            // `::<>`, or a turbofish carrying only lifetimes, provides nothing to match
            // against the declaration, so everything stays inferred.
            && turbofish.args.iter().any(|arg| {
                matches!(
                    arg,
                    syn::GenericArgument::Type(_) | syn::GenericArgument::Const(_)
                )
            })
        {
            let mapping = self.explicit_param_mapping(&method, turbofish, context)?;
            method = method
                .substitute_params(context.substitution(&mapping))
                .or_err_span(self.method.span())?;
        }
        let method_receiver_type = method
            .receiver_type()
            .context(context.error_level, "missing receiver type")?;
        context.equalize_types(
            method_receiver_type,
            method.ident().span(),
            &receiver_type,
            Some(&self.receiver.span),
        )?;

        CallExpression::from_method(
            &method,
            once(receiver_expr)
                .chain(self.arguments.iter().cloned())
                .collect(),
            &self.span,
            &self.method.span().clone(),
            &self.span,
            true,
            Some(&self.method),
            context,
        )
        .map(Some)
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
