use {
    crate::{
        Error, ErrorId,
        analysis::{
            context::AnalysisContext,
            expression::{CallExpression, Expression},
            local::Local,
        },
        bail,
        context::InterpreterContext,
        definitions::MethodDefinition,
        error::{Context, ErrorLevel, Result, ResultCollector, VecErrorDetailExt},
        execution::{ExecutionContext, ExpressionOutput},
        scopes::find_matching_method,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::iter::once,
    syn::spanned::Spanned,
};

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
            let substituted = results.add_value(type_.substitute_params(
                context.interpreter,
                &self.syn_repr.span(),
                context.current_type_substitutions,
                context.error_level,
            ));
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

        let mut error_details = Vec::new();
        match find_matching_method(
            context.interpreter,
            &context.scope_path,
            Some(context.binding_frames),
            &self.receiver.type_,
            &self.syn_repr.method,
            context.error_level,
        ) {
            Ok(method) => {
                return Ok(Some((
                    (*self.receiver).clone(),
                    self.receiver.type_.clone(),
                    method,
                )));
            }
            Err(err) => {
                error_details.extend_from_slice(err.details());
            }
        }

        match find_matching_method(
            context.interpreter,
            &context.scope_path,
            Some(context.binding_frames),
            &Type::new_ref(self.receiver.type_.clone()),
            &self.syn_repr.method,
            context.error_level,
        ) {
            Ok(method) => {
                let receiver_expr = Expression::new_reference((*self.receiver).clone(), false);
                return Ok(Some((
                    receiver_expr,
                    Type::new_ref(self.receiver.type_.clone()),
                    method,
                )));
            }
            Err(err) => {
                error_details.add_details_filtering_first(
                    context.error_level,
                    &err,
                    ErrorId::AssociatedItemNotFound,
                );
            }
        }

        Err(Error::from_details(error_details))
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
        let method = method.substitute_params(
            context.interpreter,
            self.syn_repr.method.span(),
            &mapping,
            None,
            context.error_level,
        )?;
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

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        // Analysis promotes every method call to a `CallExpression`; reaching this means
        // the body was executed without being fully resolved.
        crate::bail!(
            context.error_level,
            "method call was not resolved during analysis"
        );
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            receiver: Box::new(self.receiver.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?),
            generic_arguments: self
                .generic_arguments
                .iter()
                .map(|type_| type_.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            arguments: self
                .arguments
                .iter()
                .map(|argument| argument.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }

    pub fn lift_temporaries(&mut self, context: &mut AnalysisContext<'_>) -> Vec<Local> {
        let mut temporaries = Vec::new();
        // The receiver is auto-referenced, so a receiver that is already a place is left
        // alone by `extract_into_temporary` rather than borrowed from a copy.
        if let Some(local) = self.receiver.extract_into_temporary(context) {
            temporaries.push(local);
        }
        for argument in &mut self.arguments {
            if let Some(local) = argument.extract_into_temporary(context) {
                temporaries.push(local);
            }
        }
        temporaries
    }
}
