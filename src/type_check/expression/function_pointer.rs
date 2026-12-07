use {
    crate::{
        definitions::{FunctionDefinition, SubstitutionContext, WrittenGenerics},
        error::Result,
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::Ident,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionPointerExpression {
    pub definition: FunctionDefinition,
    /// The lifetimes written where the function is named, which the definition does not
    /// have.
    pub written: WrittenGenerics,
    /// The method name, when this callable came from method-call syntax.
    ///
    /// Only used to turn a substitution failure into a diagnostic that names the method.
    pub method: Option<Ident>,
    pub span: Span,
}

impl FunctionPointerExpression {
    pub fn new(definition: FunctionDefinition, span: &Span) -> Self {
        Self {
            definition,
            written: WrittenGenerics::default(),
            method: None,
            span: span.clone(),
        }
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            definition: self.definition.substitute_params(context)?,
            written: self.written.substitute_params(context)?,
            method: self.method.clone(),
            span: self.span.clone(),
        })
    }
}
