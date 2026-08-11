use {
    crate::{
        analysis::{ParameterDependentMethod, function::FunctionAnalysisContext},
        bail,
        context::InterpreterContext,
        definitions::FunctionDefinition,
        error::{Error, ErrorId, ErrorLevel, Result, unsupported},
        type_::Type,
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::borrow::Cow,
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum FunctionPointerExpressionKind {
    // Functions, methods (both inherent and trait impls),
    // tuple struct/variant constructors
    Function(FunctionDefinition),
    // Trait impl method on a type that is not yet substituted.
    ParameterDependent(ParameterDependentMethod),
}

impl FunctionPointerExpressionKind {
    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(match self {
            FunctionPointerExpressionKind::Function(definition) => {
                FunctionPointerExpressionKind::Function(definition.substitute_params(
                    context,
                    span,
                    mapping,
                    error_level,
                )?)
            }
            FunctionPointerExpressionKind::ParameterDependent(method) => {
                FunctionPointerExpressionKind::ParameterDependent(method.substitute_params(
                    context,
                    span,
                    mapping,
                    error_level,
                )?)
            }
        })
    }
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynExprFunctionPointer {
    Path(syn::ExprPath),
    MethodCall(syn::ExprMethodCall),
    Binary(syn::ExprBinary),
    Unary(syn::ExprUnary),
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
    pub kind: FunctionPointerExpressionKind,
    pub syn_repr: SynExprFunctionPointer,
}

impl FunctionPointerExpression {
    pub fn new(
        kind: impl Into<FunctionPointerExpressionKind>,
        syn_repr: impl Into<SynExprFunctionPointer>,
    ) -> Self {
        Self {
            kind: kind.into(),
            syn_repr: syn_repr.into(),
        }
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        match &mut self.kind {
            FunctionPointerExpressionKind::Function(definition) => {
                *definition = definition
                    .substitute_params(
                        context.interpreter,
                        &self.syn_repr.span(),
                        context.current_type_substitutions,
                        context.error_level,
                    )
                    .map_err(|err| {
                        if let Some(syn_method) = self.syn_repr.as_method_call() {
                            let Some(first_arg) = definition.fn_type().arguments().first() else {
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
            }
            FunctionPointerExpressionKind::ParameterDependent(method) => {
                // TODO: verify bounds
                *method = method.substitute_params(
                    context.interpreter,
                    &self.syn_repr.span(),
                    context.current_type_substitutions,
                    context.error_level,
                )?;
            }
        };
        let fn_type = match &self.kind {
            FunctionPointerExpressionKind::Function(definition) => definition.fn_type(),
            FunctionPointerExpressionKind::ParameterDependent(_method) => {
                bail!(unsupported(
                    &self.syn_repr.span(),
                    "ParameterDependentMethod type",
                    context.error_level
                ));
            }
        };
        context.equalize_types(
            &Type::Fn(Box::new(fn_type.clone())),
            &self.syn_repr.span(),
            self_type,
            None,
        )
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            kind: self
                .kind
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
