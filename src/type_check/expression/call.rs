use {
    crate::{
        Context,
        definitions::{
            Bound, Bounds, MethodDefinition, ParamMapping, ParameterValue, Requirement,
            SubstitutionContext, TraitInstance,
        },
        error::{Error, ErrorId, Result, ResultCollector, WithErrSpan},
        scoped,
        type_::Type,
        type_check::{
            ClosureKind,
            context::AnalysisContext,
            expression::{
                Expression, ExpressionKind, FunctionPointerExpression,
                deref::{coerce_deref, coerce_pointer, coerce_reborrow, coerce_unsize_to_dyn},
            },
        },
        well_known::WELL_KNOWN,
    },
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::mem,
    syn::Ident,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallExpression {
    pub callable: Box<Expression>,
    pub arguments: Vec<Expression>,
    /// Span of the operator or method name this call came from.
    ///
    /// A call written as `a + b` or `a[i]` reports a failure to resolve it against the
    /// operator rather than the whole expression.
    pub operation_span: Span,
    /// Whether the first argument is a receiver the caller did not write: method-call
    /// syntax, or a receiver inserted when a closure or a call through an `Fn` bound was
    /// promoted to a call of the function behind it.
    ///
    /// Only the argument-count diagnostic reads this, so that it counts the arguments the
    /// caller actually wrote.
    pub has_implicit_receiver: bool,
    pub span: Span,
}

impl CallExpression {
    pub fn from_call(
        span: &Span,
        func_span: &Span,
        callable: &scoped::Expr,
        arguments: &[scoped::Expr],
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            callable: Box::new(Expression::new(callable, context)?),
            arguments: arguments
                .iter()
                .map(|element| Expression::new(element, context))
                .collect::<Result<_>>()?,
            operation_span: func_span.clone(),
            has_implicit_receiver: false,
            span: span.clone(),
        })
    }

    /// Build the call an operator, a method call or a `?` stands for.
    ///
    /// `operation_span` is what a failure to resolve the call points at -- the operator, the
    /// method name, the `?` -- and `callable_span` is what the callable expression itself is
    /// attributed to.
    #[allow(clippy::too_many_arguments)]
    pub fn from_method(
        method: &MethodDefinition,
        arguments: Vec<Expression>,
        span: &Span,
        operation_span: &Span,
        callable_span: &Span,
        has_implicit_receiver: bool,
        method_ident: Option<&Ident>,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let mut mapping = context.insert_unknowns_mapping(method.as_function().params());
        if let Some(generics) = method.as_function().impl_or_trait_params() {
            mapping.add_from(context.insert_unknowns_mapping(generics));
        }
        let method = method
            .substitute_params(context.substitution(&mapping))
            .or_err_span(operation_span)?;

        let callable = FunctionPointerExpression {
            definition: method.as_function().clone(),
            method: method_ident.cloned(),
            span: callable_span.clone(),
        };

        Ok(CallExpression {
            callable: Box::new(Expression {
                kind: callable.into(),
                type_: method.as_function().fn_type().clone().into(),
                span: callable_span.clone(),
            }),
            arguments,
            operation_span: operation_span.clone(),
            has_implicit_receiver,
            span: span.clone(),
        })
    }

    // Propagate argument types from callable's bounds to the closures and function
    // pointers used as arguments.
    fn propagate_fn_args_from_callable_bounds(
        &mut self,
        results: &mut ResultCollector,
        context: &mut AnalysisContext<'_>,
    ) -> Result<()> {
        let ExpressionKind::FunctionPointer(callable) = &self.callable.kind else {
            return Ok(());
        };
        if !self
            .arguments
            .iter()
            .any(|arg| arg.type_.is_closure() || arg.type_.as_fn().is_some())
        {
            return Ok(());
        }
        for (type_, args_from_bound, bound_span) in
            find_fn_bounds(callable.definition.params().bounds())
        {
            let Some(arg_index) = callable
                .definition
                .fn_type()
                .arguments()
                .iter()
                .position(|arg| arg == type_)
            else {
                continue;
            };
            let Some(arg) = self.arguments.get(arg_index) else {
                continue;
            };
            // A closure keeps its argument types in the registry, a function pointer
            // carries them in its own type.
            let (provided_args, provided_span, provided_description) = {
                if let Some(arg_type) = arg.type_.as_closure()
                    && let Some(closure) = context.closures.get(arg_type.closure_scope_path())
                {
                    (
                        closure.arguments.clone(),
                        closure.spans.or1_token.span.clone(),
                        "closure",
                    )
                } else if let Some(fn_type) = arg.type_.as_fn() {
                    (fn_type.arguments().to_vec(), arg.span.clone(), "function")
                } else {
                    continue;
                }
            };
            if provided_args.len() == args_from_bound.len() {
                for (provided_arg, arg_from_bound) in provided_args.iter().zip(args_from_bound) {
                    // TODO: better spans
                    results.add(context.equalize_types(
                        provided_arg,
                        &provided_span,
                        arg_from_bound,
                        Some(bound_span),
                    ));
                }
            } else {
                results.add(Err(Error::new(
                    ErrorId::InvalidNumberOfArguments,
                    &self.span,
                    format!(
                        "closure type mismatch: expected a function or closure \
                                that accepts {} arguments, provided {} with {} arguments",
                        args_from_bound.len(),
                        provided_description,
                        provided_args.len(),
                    ),
                    "invalid number of arguments",
                    context.error_level,
                )));
            }
        }
        Ok(())
    }

    pub(super) fn promote_generic_fn_call(
        &mut self,
        context: &mut AnalysisContext<'_>,
    ) -> Result<()> {
        // TODO: support callables with ref type
        if !self.callable.type_.is_parameter() {
            return Ok(());
        }
        let requirements = context
            .knowns
            .as_bounds()
            .items()
            .iter()
            .flat_map(|bound| {
                match bound {
                    Bound::Type {
                        type_,
                        requirements,
                        ..
                    } => {
                        if type_ == &self.callable.type_ {
                            Some(requirements)
                        } else {
                            None
                        }
                    }
                    // An equality constraint names no trait to call through.
                    Bound::AssociatedType { .. } => None,
                }
                .into_iter()
                .flatten()
                .map(|requirement| {
                    let Requirement::Trait(requirement) = requirement;
                    requirement
                })
            })
            .collect_vec();
        if let Some(trait_instance) = requirements
            .iter()
            .find(|r| r.trait_().trait_path() == &WELL_KNOWN.traits.fn_)
        {
            self.promote_generic_fn_call_single(context, trait_instance, "call", ClosureKind::Fn)?;
        } else if let Some(trait_instance) = requirements
            .iter()
            .find(|r| r.trait_().trait_path() == &WELL_KNOWN.traits.fn_mut)
        {
            self.promote_generic_fn_call_single(
                context,
                trait_instance,
                "call_mut",
                ClosureKind::FnMut,
            )?;
        } else if let Some(trait_instance) = requirements
            .iter()
            .find(|r| r.trait_().trait_path() == &WELL_KNOWN.traits.fn_once)
        {
            self.promote_generic_fn_call_single(
                context,
                trait_instance,
                "call_once",
                ClosureKind::FnOnce,
            )?;
        }
        Ok(())
    }

    fn promote_generic_fn_call_single(
        &mut self,
        context: &mut AnalysisContext<'_>,
        trait_instance: &TraitInstance,
        fn_ident: &str,
        closure_kind: ClosureKind,
    ) -> Result<()> {
        let callable_span = self.callable.span.clone();
        let mut mapping = ParamMapping::from_type_pair(
            trait_instance.trait_().self_param().clone().into(),
            self.callable.type_.clone(),
        );
        // `call` returns `Self::Output`, which `FnOnce` declares. Substituting the method
        // swaps our knowns out for the `Fn` trait's own, so what a parenthesized bound said
        // about the return type is handed over as an explicit rewrite of the projection
        // instead -- the mapping is what survives that swap.
        //
        // That substitution is memoized under `FunctionBodyInstantiation`, whose key does not
        // mention the mapping, so these entries must not be able to change the result for a
        // key they share. `Self::Output` is the only projection `call`'s signature has, and
        // both halves of the single entry that rewrites it -- `Self` and the trait's `Args`
        // -- are in that key, as `impl_params`. `Self` is a type parameter here, because the
        // caller returns early for anything else, so the key names one declaration site and
        // its bounds are what fixed the constraint in the first place. Every other entry
        // addresses a projection that does not occur in what is being substituted.
        mapping.add_from(context.knowns.associated_type_mapping());
        let function = trait_instance
            .definition(context.definitions, context.knowns, context.error_level)?
            .item(&Ident::new(fn_ident, Span::call_site()))?
            .as_method()
            .context(context.error_level, "fn trait item is not a method")?
            .as_function()
            .substitute_params(context.substitution(&mapping))
            .or_err_span(&callable_span)?;
        let old_callable = mem::replace(
            &mut *self.callable,
            Expression {
                type_: function.fn_type().clone().into(),
                kind: ExpressionKind::FunctionPointer(FunctionPointerExpression {
                    definition: function,
                    method: None,
                    span: callable_span.clone(),
                }),
                span: callable_span,
            },
        );
        let self_arg = match closure_kind {
            ClosureKind::Fn | ClosureKind::FnMut => {
                Expression::new_reference(old_callable, closure_kind == ClosureKind::FnMut)
            }
            ClosureKind::FnOnce => old_callable,
        };
        self.arguments.insert(0, self_arg);
        // The caller wrote a call of `f`, not of `Fn::call(&f, ..)`, so the receiver must not
        // be counted when the argument count is reported back to them.
        self.has_implicit_receiver = true;
        Ok(())
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        for argument in &mut self.arguments {
            results.add(argument.resolve(context));
        }

        // Once we fail to resolve the callable, its signature still holds unresolved
        // parameters, and checking the arguments against those would only add
        // follow-up errors about types nobody could have inferred.
        let callable_result = self.callable.resolve(context);
        let callable_resolved = callable_result.is_ok();
        results.add(callable_result);

        self.propagate_fn_args_from_callable_bounds(&mut results, context)?;
        self.promote_generic_fn_call(context)?;
        let callable_args_and_return_type = if !callable_resolved {
            None
        } else if let ExpressionKind::FunctionPointer(callable) = &self.callable.kind {
            // A resolved function pointer already knows its signature, while
            // `self.callable.type_` only catches up on the next iteration.
            let fn_type = callable.definition.fn_type();
            Some((fn_type.arguments().to_vec(), fn_type.return_type().clone()))
        } else if let Type::Fn(fn_type) = &self.callable.type_ {
            Some((fn_type.arguments().to_vec(), fn_type.return_type().clone()))
        } else if let Type::Closure(closure_type) = &self.callable.type_ {
            let closure = context
                .closures
                .get(closure_type.closure_scope_path())
                .context(context.error_level, "unknown closure")?;
            Some((closure.arguments.clone(), closure.return_type.clone()))
        } else {
            None
        };

        if let Some((expected_arguments, expected_return)) = callable_args_and_return_type {
            if expected_arguments.len() != self.arguments.len() {
                let argument_count_adjustment = if self.has_implicit_receiver { 1 } else { 0 };
                results.add(Err(Error::new(
                    ErrorId::InvalidNumberOfArguments,
                    &self.span,
                    format!(
                        "invalid number of arguments: expected {}, provided {}",
                        expected_arguments
                            .len()
                            .saturating_sub(argument_count_adjustment),
                        self.arguments
                            .len()
                            .saturating_sub(argument_count_adjustment)
                    ),
                    "invalid number of arguments",
                    context.error_level,
                )));
            } else {
                // Pairing arguments up is only meaningful when the counts agree.
                for (index, expected) in expected_arguments.iter().enumerate() {
                    // Don't equalize argument type right away if there is a chance
                    // to apply deref coercion.
                    if context.strength == 0
                        && !context.ensure_full_resolution
                        && (expected.is_ref() || expected.is_pointer())
                        && self.arguments[index].type_.has_inference_variables()
                    {
                        continue;
                    }
                    // A reference handed to a generic parameter would pin the parameter to
                    // it, while what the call is expected to return may still settle the
                    // parameter to something the reference coerces to: `Some(buf)` where
                    // `Option<&[u8]>` is expected and `buf` is a `&mut [u8]`. Rust derives
                    // the argument's expected type from the expected return type; give that
                    // a round to arrive. An argument whose type is not visible yet may turn
                    // out to be such a reference.
                    if context.strength == 0
                        && !context.ensure_full_resolution
                        && expected.is_inference_variable()
                        && expected_return.all_inner_types().any(|t| t == expected)
                        && {
                            let provided = &self.arguments[index].type_;
                            matches!(provided, Type::Unknown(_) | Type::Infer)
                                || provided.is_ref()
                                || provided.is_pointer()
                        }
                    {
                        continue;
                    }
                    // An argument position is a coercion site: `&Smart<T>` is accepted
                    // where `&T` is wanted.
                    let coerced = results
                        .add_value(coerce_deref(context, &self.arguments[index], expected))
                        .flatten();
                    if let Some(coerced) = coerced {
                        self.arguments[index] = coerced;
                        *context.had_progress = true;
                    }
                    // `&S` coerces to `&dyn Tr`.
                    let coerced = results
                        .add_value(coerce_unsize_to_dyn(
                            context,
                            &self.arguments[index],
                            expected,
                        ))
                        .flatten();
                    if let Some(coerced) = coerced {
                        self.arguments[index] = coerced;
                        *context.had_progress = true;
                    }
                    // `&T` coerces to `*const T`.
                    let coerced = results
                        .add_value(coerce_pointer(&self.arguments[index], expected))
                        .flatten();
                    if let Some(coerced) = coerced {
                        self.arguments[index] = coerced;
                        *context.had_progress = true;
                    }
                    // Passing a `&mut` on reborrows it rather than moving it.
                    if expected == &self.arguments[index].type_
                        && let Some(coerced) = coerce_reborrow(&self.arguments[index])
                    {
                        self.arguments[index] = coerced;
                        *context.had_progress = true;
                    }
                    let provided = &self.arguments[index];
                    results.add(context.equalize_types(
                        &provided.type_,
                        &provided.span,
                        expected,
                        None,
                    ));
                }
            }
            results.add(context.equalize_types(
                self_type,
                &self.span,
                &expected_return,
                // TODO: fetch fn return type declaration span
                None,
            ));
        } else if callable_resolved && !self.callable.type_.is_unknown() {
            results.add(Err(Error::new(
                ErrorId::ExpectedFunction,
                &self.callable.span,
                format!("expected function, found {}", self.callable.type_),
                "not a function",
                context.error_level,
            )));
        }
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            callable: Box::new(self.callable.substitute_params(context)?),
            arguments: self
                .arguments
                .iter()
                .map(|argument| argument.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            operation_span: self.operation_span.clone(),
            has_implicit_receiver: self.has_implicit_receiver,
            span: self.span.clone(),
        })
    }
}

fn find_fn_bounds(bounds: &Bounds) -> impl Iterator<Item = (&Type, &[Type], &Span)> {
    bounds.items().iter().flat_map(move |bound| {
        let Bound::Type {
            type_,
            requirements,
            span,
        } = bound
        else {
            return None;
        };
        requirements.iter().find_map(|requirement| {
            let Requirement::Trait(requirement) = requirement;
            if WELL_KNOWN
                .traits
                .all_fn_traits
                .contains(requirement.trait_().trait_path())
                && let Some(ParameterValue::Type(Type::Tuple(args))) = requirement.params().first()
            {
                Some((type_, args.fields(), span))
            } else {
                None
            }
        })
    })
}
