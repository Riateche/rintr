use {
    crate::{
        analysis::context::AnalysisContext,
        context::InterpreterContext,
        definitions::FunctionDefinition,
        error::{Error, ErrorId, ErrorLevel, Result},
        execution::ExpressionOutput,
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
                &self.syn_repr.span(),
                context.current_type_substitutions,
                context.error_level,
            )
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
            &Type::Fn(Box::new(self.definition.fn_type().clone())),
            &self.syn_repr.span(),
            self_type,
            None,
        )
    }

    pub fn execute(&self) -> Result<ExpressionOutput> {
        Ok(ExpressionOutput::Value(self.definition.as_value()))
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            definition: self
                .definition
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
