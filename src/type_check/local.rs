use {
    crate::{
        definitions::SubstitutionContext,
        error::{Result, WithErrSpan},
        scoped,
        type_::Type,
        type_check::{
            context::AnalysisContext,
            expression::{Expression, coerce_deref, coerce_pointer, coerce_unsize_to_dyn},
            pattern::{BindingMode, Pattern},
        },
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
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
    pub init_value: Option<LocalInitValue>,
    pub diverge: Option<Expression>,
    pub span: Span,
}

impl Local {
    pub fn new(node: &scoped::Local, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let (pattern, type_ascription) = if let syn::Pat::Type(pat_type) = &*node.pat {
            let type_ = context.parse_type(&pat_type.ty)?;
            ((*pat_type.pat).clone(), Some(type_))
        } else {
            ((*node.pat).clone(), None)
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
            init_value,
            diverge,
            span: node.span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
        if let Some(type_ascription) = &mut self.type_ascription {
            *type_ascription = type_ascription
                .substitute_params(context.substitution(context.current_type_substitutions))
                .or_err_span(&self.span)?;
        }
        if let Some(LocalInitValue::Expression(init_value)) = &mut self.init_value {
            init_value.resolve(context)?;
        }
        self.pattern.resolve(context, Some(BindingMode::Move))?;
        // A `let` with a type is a coercion site, like an argument position: the ascription
        // is what the initializer has to reach, and it may need a `Deref` or an unsize to
        // get there.
        let mut initializer_may_still_coerce = false;
        if let Some(type_ascription) = self.type_ascription.clone()
            && let Some(LocalInitValue::Expression(init_value)) = &self.init_value
        {
            // Binding the pattern to the initializer's type while a coercion could still
            // change it would commit to the wrong one, and there is no way back. The
            // ascription is still applied below -- it is the type the binding really has.
            initializer_may_still_coerce =
                context.may_still_coerce(&type_ascription, &init_value.type_);
            if !initializer_may_still_coerce
                && let Some(coerced) = coerce_deref(context, init_value, &type_ascription)?
                    .or(coerce_unsize_to_dyn(context, init_value, &type_ascription)?)
                    .or(coerce_pointer(init_value, &type_ascription)?)
            {
                self.init_value = Some(LocalInitValue::Expression(coerced));
                *context.had_progress = true;
            }
        }
        if let Some(LocalInitValue::Expression(init_value)) = &self.init_value
            && !initializer_may_still_coerce
        {
            context.equalize_types(
                &self.pattern.type_,
                &self.pattern.syn_repr.span(),
                init_value.type_(),
                Some(&init_value.span),
            )?;
        }
        if let Some(type_ascription) = &self.type_ascription {
            // TODO: fetch type ascription span
            context.equalize_types(
                &self.pattern.type_,
                &self.pattern.syn_repr.span(),
                type_ascription,
                None,
            )?;
        }
        if let Some(diverge) = &mut self.diverge {
            diverge.resolve(context)?;
            // TODO: enforce that it diverges
        }
        Ok(())
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            pattern: self.pattern.substitute_params(context)?,
            type_ascription: self
                .type_ascription
                .as_ref()
                .map(|type_| type_.substitute_params(context))
                .transpose()?,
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
            span: self.span.clone(),
        })
    }
}
