use {
    crate::{
        analysis::{ParameterDependentConst, function::FunctionAnalysisContext},
        bail,
        context::InterpreterContext,
        definitions::ConstDefinition,
        error::{ErrorLevel, Result, unsupported},
        type_::Type,
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum ConstKind {
    Resolved(ConstDefinition),
    ParameterDependent(ParameterDependentConst),
}

impl ConstKind {
    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(match self {
            ConstKind::Resolved(definition) => ConstKind::Resolved(definition.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?),
            ConstKind::ParameterDependent(const_) => ConstKind::ParameterDependent(
                const_.substitute_params(context, span, mapping, error_level)?,
            ),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstExpression {
    pub kind: ConstKind,
    pub syn_repr: syn::ExprPath,
}

impl ConstExpression {
    pub fn new(kind: impl Into<ConstKind>, syn_repr: syn::ExprPath) -> Self {
        Self {
            kind: kind.into(),
            syn_repr,
        }
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        match &mut self.kind {
            ConstKind::Resolved(definition) => {
                *definition = definition.substitute_params(
                    context.interpreter,
                    &self.syn_repr.span(),
                    context.current_type_substitutions,
                    context.error_level,
                )?;
            }
            ConstKind::ParameterDependent(const_) => {
                *const_ = const_.substitute_params(
                    context.interpreter,
                    &self.syn_repr.span(),
                    context.current_type_substitutions,
                    context.error_level,
                )?;
            }
        }
        let type_ = match &self.kind {
            ConstKind::Resolved(definition) => definition.type_(),
            ConstKind::ParameterDependent(_item) => {
                bail!(unsupported(
                    &self.syn_repr,
                    "ParameterDependentConst type",
                    context.error_level
                ));
            }
        };
        context.equalize_types(type_, &self.syn_repr.span(), self_type, None)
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
