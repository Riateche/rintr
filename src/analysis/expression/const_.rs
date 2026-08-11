use {
    crate::{
        analysis::{ParameterDependentConst, function::FunctionAnalysisContext},
        bail,
        definitions::ConstDefinition,
        error::{Result, unsupported},
        type_::Type,
    },
    derive_more::From,
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, From)]
pub enum ConstKind {
    Resolved(ConstDefinition),
    ParameterDependent(ParameterDependentConst),
}

#[derive(Debug, Clone)]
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
}
