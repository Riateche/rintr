use {
    crate::{
        Context,
        definitions::{
            Bound, MethodDefinition, ParamMapping, Requirement, SubstitutionContext, TraitInstance,
        },
        error::{Result, WithErrSpan},
        scoped,
        type_check::{
            ClosureKind,
            context::AnalysisContext,
            expression::{Expression, ExpressionKind, FunctionPointerExpression},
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
    /// Whether this is the call a `*a` or an `a[i]` stands for, rather than one that is
    /// written. Such a call is a part of the place expression it was put in for: a
    /// temporary that `a` is in lasts as long as the place has to.
    pub is_place_operator: bool,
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
            is_place_operator: false,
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
            is_place_operator: false,
            span: span.clone(),
        })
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
            is_place_operator: self.is_place_operator,
            span: self.span.clone(),
        })
    }
}
