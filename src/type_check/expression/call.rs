use {
    crate::{
        bail,
        definitions::{MethodDefinition, ParamMapping},
        error::{Error, ErrorId, ErrorLevel, Result, ResultCollector, WithErrSpan},
        packages::Definitions,
        type_::Type,
        type_check::{
            context::AnalysisContext,
            expression::{
                Expression, ExpressionKind, FunctionPointerExpression, SynExprFunctionPointer,
                deref::{coerce_deref, coerce_pointer},
                unary::SynExprUnary,
            },
        },
    },
    derive_more::From,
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
            SynExprCall::Unary(expr) => expr.op_span(),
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

        let mut mapping = context.insert_unknowns_mapping(method.as_function().params());
        if let Some(generics) = method.as_function().impl_or_trait_params() {
            mapping.add_from(context.insert_unknowns_mapping(generics));
        }
        let method = method
            .substitute_params(context.interpreter, &mapping, None, context.error_level)
            .or_err_span(&operation_span)?;

        let callable = FunctionPointerExpression {
            definition: method.as_function().clone(),
            syn_repr: operation_repr,
        };

        Ok(CallExpression {
            callable: Box::new(Expression {
                kind: callable.into(),
                type_: method.as_function().fn_type().clone().into(),
                syn_repr: callable_syn_expr,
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
            let expected_arguments = fn_type.arguments().to_vec();
            let expected_return = fn_type.return_type().clone();

            if expected_arguments.len() != self.arguments.len() {
                let argument_count_adjustment = if self.syn_repr.is_method_call() { 1 } else { 0 };
                results.add(Err(Error::new(
                    ErrorId::InvalidNumberOfArguments,
                    &self.syn_repr.span(),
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
                    // An argument position is a coercion site: `&Smart<T>` is accepted
                    // where `&T` is wanted.
                    let coerced = results
                        .add_value(coerce_deref(context, &self.arguments[index], expected))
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
                    let provided = &self.arguments[index];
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
                &expected_return,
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

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            callable: Box::new(
                self.callable
                    .substitute_params(context, mapping, error_level)?,
            ),
            arguments: self
                .arguments
                .iter()
                .map(|argument| argument.substitute_params(context, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
