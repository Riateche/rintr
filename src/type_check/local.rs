use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        scoped,
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression, pattern::Pattern},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LocalInitValue {
    Expression(Expression),
    Argument(usize),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Local {
    pub pattern: Pattern,
    pub type_ascription: Option<Type>,
    /// Where the type is written, for a `let` in the source that has one.
    pub type_ascription_span: Option<Span>,
    pub init_value: Option<LocalInitValue>,
    pub diverge: Option<Expression>,
    /// Whether this is a `super let`, whose variables outlive the block it is in: see
    /// [`SUPER_LET_ATTRIBUTE`](scoped::SUPER_LET_ATTRIBUTE).
    pub is_super: bool,
    pub span: Span,
}

impl Local {
    pub fn new(node: &scoped::Local, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let (pattern, type_ascription, type_ascription_span) =
            if let syn::Pat::Type(pat_type) = &*node.pat {
                let type_ = context.parse_type(&pat_type.ty)?;
                let span = pat_type.ty.span().into_owned();
                ((*pat_type.pat).clone(), Some(type_), Some(span))
            } else {
                ((*node.pat).clone(), None, None)
            };
        // The bindings the pattern introduces are not in scope in the initializer or in
        // the `else` block of a `let ... else`: `let a = a + 1;` reads the `a` that previously
        // existed. The pattern is still built first, so that its bindings keep their
        // place in the order inference variables are created in, and temporarily taken out of scope
        // while the initializer is being built.
        let first_new_binding_index = context.binding_frames.last()?.bindings().len();
        let pattern = Pattern::new(pattern, context)?;
        let new_bindings = context
            .binding_frames
            .last_mut()?
            .split_off_bindings(first_new_binding_index);
        let init_value = node
            .init
            .as_ref()
            .map(|init| Expression::new(init, context))
            .transpose()?
            .map(LocalInitValue::Expression);
        let diverge = node
            .diverge
            .as_ref()
            .map(|diverge| Expression::new(diverge, context))
            .transpose()?;
        context
            .binding_frames
            .last_mut()?
            .extend_bindings(new_bindings);
        Ok(Self {
            pattern,
            type_ascription,
            type_ascription_span,
            init_value,
            diverge,
            is_super: node.is_super,
            span: node.span.clone(),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            pattern: self.pattern.substitute_params(context)?,
            type_ascription: self
                .type_ascription
                .as_ref()
                .map(|type_| type_.substitute_params(context))
                .transpose()?,
            type_ascription_span: self.type_ascription_span.clone(),
            init_value: self
                .init_value
                .as_ref()
                .map(|value| match value {
                    LocalInitValue::Expression(expression) => Ok(LocalInitValue::Expression(
                        expression.substitute_params(context)?,
                    )),
                    LocalInitValue::Argument(pos) => Ok(LocalInitValue::Argument(*pos)),
                })
                .transpose()?,
            diverge: self
                .diverge
                .as_ref()
                .map(|diverge| diverge.substitute_params(context))
                .transpose()?,
            is_super: self.is_super,
            span: self.span.clone(),
        })
    }
}
