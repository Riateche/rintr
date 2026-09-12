use {
    crate::{
        Error, ErrorId, bail,
        definitions::MethodDefinition,
        error::{Context, ErrorLevel, Result, ResultCollector, VecErrorDetailExt, WithErrSpan},
        packages::Definitions,
        packages::find_matching_method,
        type_::{RefType, Type},
        type_check::{
            context::AnalysisContext,
            expression::{
                CallExpression, Expression,
                deref::{TypeDerefInfo, deref_lookup, deref_step_to_expression},
                unary::SynExprUnary,
            },
        },
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::iter::once,
    syn::spanned::Spanned,
};

/// How far a receiver may be dereferenced while looking for a method.
///
/// It guards against a cyclic `impl Deref for A { type Target = A; }`.
const MAX_AUTODEREF_STEPS: usize = 16;

// Temporary representation, should be promoted to `CallExpression`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MethodCallExpression {
    pub receiver: Box<Expression>,
    pub generic_arguments: Vec<Type>,
    pub arguments: Vec<Expression>,
    pub syn_repr: syn::ExprMethodCall,
}

impl MethodCallExpression {
    pub fn new(syn_repr: syn::ExprMethodCall, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut generic_arguments = Vec::new();
        if let Some(turbofish) = &syn_repr.turbofish {
            for arg in &turbofish.args {
                #[expect(clippy::single_match)]
                match arg {
                    syn::GenericArgument::Type(type_) => {
                        generic_arguments.push(context.parse_type(type_)?);
                    }
                    // TODO: support other options
                    _ => {}
                }
            }
        }
        Ok(Self {
            receiver: Box::new(Expression::new((*syn_repr.receiver).clone(), context)?),
            generic_arguments,
            arguments: syn_repr
                .args
                .iter()
                .map(|element| Expression::new(element.clone(), context))
                .collect::<Result<_>>()?,
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, _self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        for type_ in &mut self.generic_arguments {
            let substituted = results.add_value(
                type_
                    .substitute_params(
                        context.interpreter,
                        context.current_type_substitutions,
                        context.error_level,
                    )
                    .or_err_span(&self.syn_repr.span()),
            );
            if let Some(substituted) = substituted {
                *type_ = substituted;
            }
        }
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
        if self.receiver.type_.is_unknown() {
            // Searching for the method now would match it against a type we haven't
            // inferred yet and bind the call to whatever turned up. Wait for the
            // receiver instead; if it never resolves, that is the error to report.
            return Ok(None);
        }

        let span = self.syn_repr.receiver.span();
        let mut error_details = Vec::new();
        let mut reported_error = false;
        let mut current = self.receiver.type_.clone();

        for depth in 0..MAX_AUTODEREF_STEPS {
            let autorefs: &[Option<bool>] = if depth == 0 {
                &[None, Some(false), Some(true)]
            } else {
                // Cannot move out of Deref impl.
                &[Some(false), Some(true)]
            };
            for autoref in autorefs.iter().copied() {
                let receiver_type = match autoref {
                    None => current.clone(),
                    Some(is_mutable) => RefType::new(current.clone(), is_mutable).into(),
                };
                let method = match find_matching_method(
                    context.interpreter,
                    &context.scope_path,
                    Some(context.binding_frames),
                    &receiver_type,
                    &self.syn_repr.method,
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
            match deref_lookup(context, &current, false, &span)? {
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
            let TypeDerefInfo::Step(step) = deref_lookup(context, &receiver.type_, mutable, span)?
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
                SynExprUnary::AutoDeref((*self.syn_repr.receiver).clone()),
            )?;
        }
        Ok(match autoref {
            None => receiver,
            Some(is_mutable) => Expression::new_reference(receiver, is_mutable),
        })
    }

    pub fn promote(&self, context: &mut AnalysisContext<'_>) -> Result<Option<CallExpression>> {
        let Some((receiver_expr, receiver_type, method)) = self.find_method(context)? else {
            if context.ensure_full_resolution {
                bail!(Error::new(
                    ErrorId::UnresolvedMethod,
                    &self.syn_repr.method,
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
        let method = method
            .substitute_params(context.interpreter, &mapping, None, context.error_level)
            .or_err_span(self.syn_repr.method.span())?;
        let method_receiver_type = method
            .receiver_type()
            .context(context.error_level, "missing receiver type")?;
        context.equalize_types(
            method_receiver_type,
            method.ident().span(),
            &receiver_type,
            Some(&self.receiver.syn_repr.span()),
        )?;

        CallExpression::from_method(
            &method,
            once(receiver_expr)
                .chain(self.arguments.iter().cloned())
                .collect(),
            self.syn_repr.clone(),
            context,
        )
        .map(Some)
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            receiver: Box::new(
                self.receiver
                    .substitute_params(context, mapping, error_level)?,
            ),
            generic_arguments: self
                .generic_arguments
                .iter()
                .map(|type_| type_.substitute_params(context, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            arguments: self
                .arguments
                .iter()
                .map(|argument| argument.substitute_params(context, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
