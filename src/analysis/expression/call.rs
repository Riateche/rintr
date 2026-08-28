use {
    crate::{
        analysis::{
            context::AnalysisContext,
            expression::{
                Expression, ExpressionKind, FunctionPointerExpression, SynExprFunctionPointer,
                unary::SynExprUnary,
            },
        },
        bail,
        context::InterpreterContext,
        definitions::MethodDefinition,
        error::{Error, ErrorId, ErrorLevel, Result, ResultCollector},
        execution::{
            ExecutionContext, ExpressionOutput, ExpressionOutput2, call_function, call_function2,
        },
        pass_control_flow, pass_control_flow2,
        type_::Type,
        value::FnValue,
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::borrow::Cow,
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynExprCall {
    Call(syn::ExprCall),
    MethodCall(syn::ExprMethodCall),
    Binary(syn::ExprBinary),
    Unary(SynExprUnary),
    Index(syn::ExprIndex),
}

impl From<SynExprCall> for syn::Expr {
    fn from(value: SynExprCall) -> Self {
        match value {
            SynExprCall::Call(expr) => syn::Expr::Call(expr),
            SynExprCall::MethodCall(expr) => syn::Expr::MethodCall(expr),
            SynExprCall::Binary(expr) => syn::Expr::Binary(expr),
            SynExprCall::Unary(expr) => match expr {
                SynExprUnary::Regular(expr) => syn::Expr::Unary(expr),
                SynExprUnary::AutoDeref(expr) => expr,
            },
            SynExprCall::Index(expr) => syn::Expr::Index(expr),
        }
    }
}

impl SynExprCall {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynExprCall::Call(expr) => expr.span(),
            SynExprCall::MethodCall(expr) => expr.span(),
            SynExprCall::Binary(expr) => expr.span(),
            SynExprCall::Unary(expr) => expr.span(),
            SynExprCall::Index(expr) => expr.span(),
        }
    }

    /// Returns `true` if the syn expr call is [`MethodCall`].
    ///
    /// [`MethodCall`]: SynExprCall::MethodCall
    #[must_use]
    pub fn is_method_call(&self) -> bool {
        matches!(self, Self::MethodCall(..))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallExpression {
    pub callable: Box<Expression>,
    pub arguments: Vec<Expression>,
    pub syn_repr: SynExprCall,
}

impl CallExpression {
    pub fn from_call(syn_repr: syn::ExprCall, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            callable: Box::new(Expression::new((*syn_repr.func).clone(), context)?),
            arguments: syn_repr
                .args
                .iter()
                .map(|element| Expression::new(element.clone(), context))
                .collect::<Result<_>>()?,
            syn_repr: syn_repr.into(),
        })
    }

    pub fn from_method(
        method: &MethodDefinition,
        arguments: Vec<Expression>,
        syn_repr: impl Into<SynExprCall>,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let syn_repr = syn_repr.into();
        let operation_span = match &syn_repr {
            SynExprCall::Call(expr) => expr.func.span(),
            SynExprCall::MethodCall(expr) => Cow::Borrowed(expr.method.span()),
            SynExprCall::Binary(expr) => expr.op.span(),
            SynExprCall::Unary(expr) => Cow::Owned(expr.op().span().into_owned()),
            SynExprCall::Index(expr) => Cow::Owned(expr.bracket_token.span.open()),
        };
        let callable_syn_expr = match &syn_repr {
            SynExprCall::Call(expr) => (*expr.func).clone(),
            SynExprCall::MethodCall(expr) => syn::Expr::MethodCall(expr.clone()),
            SynExprCall::Binary(expr) => syn::Expr::Binary(expr.clone()),
            SynExprCall::Unary(expr) => match expr {
                SynExprUnary::Regular(expr) => syn::Expr::Unary(expr.clone()),
                SynExprUnary::AutoDeref(expr) => expr.clone(),
            },
            SynExprCall::Index(expr) => syn::Expr::Index(expr.clone()),
        };
        let operation_repr = match &syn_repr {
            SynExprCall::Call(_) => bail!(
                context.error_level,
                "SynExprCall::Call in CallExpression::from_method"
            ),
            SynExprCall::MethodCall(expr) => SynExprFunctionPointer::MethodCall(expr.clone()),
            SynExprCall::Binary(expr) => SynExprFunctionPointer::Binary(expr.clone()),
            SynExprCall::Unary(expr) => SynExprFunctionPointer::Unary(expr.clone()),
            SynExprCall::Index(expr) => SynExprFunctionPointer::Index(expr.clone()),
        };

        let mut mapping = context.insert_unknowns_mapping(method.as_function().type_params());
        if let Some(generics) = method.as_function().impl_or_trait_params() {
            mapping.extend(context.insert_unknowns_mapping(generics));
        }
        let method = method.substitute_params(
            context.interpreter,
            &operation_span,
            &mapping,
            None,
            context.error_level,
        )?;

        let callable = FunctionPointerExpression {
            definition: method.as_function().clone(),
            syn_repr: operation_repr,
        };

        Ok(CallExpression {
            callable: Box::new(Expression {
                kind: callable.into(),
                type_: method.as_function().fn_type().clone().into(),
                syn_repr: callable_syn_expr,
                stack_frame_slice: None,
            }),
            arguments,
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        for argument in &mut self.arguments {
            results.add(argument.resolve(context));
        }

        // Once we fail to resolve the callable, its signature still holds unresolved
        // parameters, and checking the arguments against those would only add
        // follow-up errors about types nobody could have inferred.
        let callable_result = self.callable.resolve(context);
        let callable_resolved = callable_result.is_ok();
        results.add(callable_result);

        let callable_fn_type = if !callable_resolved {
            None
        } else if let ExpressionKind::FunctionPointer(callable) = &self.callable.kind {
            // A resolved function pointer already knows its signature, while
            // `self.callable.type_` only catches up on the next iteration.
            Some(Cow::Owned(callable.definition.fn_type().clone()))
        } else {
            self.callable.type_.as_fn().map(Cow::Borrowed)
        };

        if let Some(fn_type) = callable_fn_type {
            if fn_type.arguments().len() != self.arguments.len() {
                let argument_count_adjustment = if self.syn_repr.is_method_call() { 1 } else { 0 };
                results.add(Err(Error::new(
                    ErrorId::InvalidNumberOfArguments,
                    &self.syn_repr.span(),
                    format!(
                        "invalid number of arguments: expected {}, provided {}",
                        fn_type
                            .arguments()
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
                for (provided, expected) in self.arguments.iter().zip(fn_type.arguments()) {
                    results.add(context.equalize_types(
                        &provided.type_,
                        &provided.syn_repr.span(),
                        expected,
                        None,
                    ));
                }
            }
            results.add(context.equalize_types(
                self_type,
                &self.syn_repr.span(),
                fn_type.return_type(),
                // TODO: fetch fn return type declaration span
                None,
            ));
        } else if callable_resolved && !self.callable.type_.is_unknown() {
            results.add(Err(Error::new(
                ErrorId::ExpectedFunction,
                &self.callable.syn_repr.span(),
                format!("expected function, found {}", self.callable.type_),
                "not a function",
                context.error_level,
            )));
        }
        results.into()
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        // A resolved function pointer names its definition directly; anything else has
        // to produce one as a value first.
        let definition = match &self.callable.kind {
            ExpressionKind::FunctionPointer(callable) => callable.definition.clone(),
            _ => {
                let callable = pass_control_flow!(self.callable.execute(context)?);
                callable
                    .with(&self.callable.syn_repr, |value| {
                        value.downcast_ref::<FnValue>().map(|value| value.0.clone())
                    })?
                    .ok_or_else(|| {
                        Error::new(
                            ErrorId::ExpectedFunction,
                            &self.callable.syn_repr,
                            format!("expected function, found {}", callable.type_()),
                            "not a function",
                            context.error_level,
                        )
                    })?
            }
        };

        let mut arguments = Vec::with_capacity(self.arguments.len());
        for argument in &self.arguments {
            let value = pass_control_flow!(argument.execute(context)?);
            arguments.push((argument.syn_repr.span(), value));
        }

        let value = call_function(context, &definition, arguments, &self.syn_repr.span())?;
        Ok(ExpressionOutput::Value(value))
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        // A resolved function pointer names its definition directly; anything else has
        // to produce one as a value first.
        let definition = match &self.callable.kind {
            ExpressionKind::FunctionPointer(callable) => callable.definition.clone(),
            _ => {
                let callable = pass_control_flow2!(self.callable.execute2(context)?);
                callable.load_fn(&context.interpreter.memory)?
            }
        };

        let mut arguments = Vec::with_capacity(self.arguments.len());
        for argument in &self.arguments {
            let value = pass_control_flow2!(argument.execute2(context)?);
            arguments.push((argument.syn_repr.span(), value));
        }

        let stack_memory = context.self_stack_memory()?;

        let value = call_function2(
            context,
            &definition,
            arguments,
            &stack_memory,
            &self.syn_repr.span(),
        )?;
        Ok(ExpressionOutput2::Value(value))
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            callable: Box::new(self.callable.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?),
            arguments: self
                .arguments
                .iter()
                .map(|argument| argument.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
