use {
    crate::{
        bail,
        definitions::{SubstitutionContext, TraitInstance},
        error::{Context, Error, ErrorId, Result, ResultCollector},
        operators::unary_op_to_trait,
        scoped,
        type_::{RefType, Type},
        type_check::{
            context::AnalysisContext,
            expression::{
                CallExpression, Expression, ExpressionKind,
                deref::{DerefPurpose, TypeDerefInfo, deref_lookup, deref_step_to_expression},
            },
        },
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::{Ident, UnOp, spanned::Spanned},
};

// Trait-backed unary operations will be promoted from `UnaryExpression` to `CallExpression`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnaryExpression {
    pub base: Box<Expression>,
    /// Whether this deref is written through, so it needs `DerefMut` rather than `Deref`.
    ///
    /// Only meaningful for `*`. Decided by where the expression sits rather than by any
    /// type, so it is set once at construction by whoever owns the place -- see
    /// [`Expression::mark_mutable_place`].
    pub is_mutable_place: bool,
    pub op: syn::UnOp,
    pub span: Span,
}

impl UnaryExpression {
    pub fn new(
        span: &Span,
        op: &syn::UnOp,
        base: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new(base, context)?),
            is_mutable_place: false,
            op: op.clone(),
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        results.add(self.base.resolve(context));
        //let (trait_path, _method_name) = unary_op_to_trait(&self.syn_repr.op)?;
        match self.op {
            syn::UnOp::Deref(_) => {
                if self.base.type_.is_ref() {
                    results.add(context.equalize_types(
                        &self.base.type_,
                        &self.base.span,
                        &RefType::new(self_type.clone(), self.base.type_.is_ref_mut()).into(),
                        Some(&self.span),
                    ));
                } else {
                    // A `Deref` impl knows what `*x` is well before promotion gets to
                    // run, and saying so here is what lets `let y: i64 = *b;` infer
                    // anything at all.
                    let type_deref_info = results.add_value(deref_lookup(
                        context,
                        &self.base.type_,
                        false,
                        DerefPurpose::Explicit,
                        &self.span,
                    ));
                    if let Some(type_deref_info) = type_deref_info {
                        match type_deref_info {
                            TypeDerefInfo::Step(step) => {
                                results.add(context.equalize_types(
                                    self_type,
                                    &self.span,
                                    &step.target,
                                    Some(&self.base.span),
                                ));
                            }
                            TypeDerefInfo::Unknown if !context.ensure_full_resolution => {
                                // Not yet inferred: this is the one case worth waiting on, so
                                // report it only once the loop has given up.
                            }
                            TypeDerefInfo::Unknown
                            | TypeDerefInfo::NoDeref
                            | TypeDerefInfo::NoDerefMut => {
                                results.add(Err(Error::new(
                                    ErrorId::DerefMutFailed,
                                    &self.span,
                                    format!(
                                        "{} cannot be dereferenced",
                                        self.base.type_.description_for_error()
                                    ),
                                    "not a reference",
                                    context.error_level,
                                )));
                            }
                        }
                    }
                }
            }
            syn::UnOp::Not(_) | syn::UnOp::Neg(_) => {
                if self
                    .base
                    .type_
                    .as_numeric()
                    .is_some_and(|n| n.is_unknown_integer())
                    && self_type.as_numeric().is_some_and(|n| n.is_known_integer())
                {
                    results.add(context.equalize_types(
                        &self.base.type_,
                        &self.base.span,
                        self_type,
                        Some(&self.span),
                    ));
                }
            }
            _ => results.add(Err(Error::new(
                ErrorId::Internal,
                &self.op,
                "unknown unary operator",
                "unknown operator",
                context.error_level,
            ))),
        }
        results.into()
    }

    pub fn promote(&self, context: &mut AnalysisContext<'_>) -> Result<Option<ExpressionKind>> {
        if matches!(self.op, UnOp::Deref(_)) {
            // A reference, a raw pointer and a box all dereference without a trait, which is
            // what `deref_lookup` calls a built-in step -- and a built-in step is not a
            // promotion at all: `resolve` has already taken the type from it, and
            // rebuilding the node here would only hand back the node we started with, as
            // progress, on every pass. The second guard covers the pass right after this
            // one promoted: the call we produced is typed `&Target`, but an operand's type
            // only catches up on the next iteration, so without it we would promote our
            // own output.
            if self.base.type_.pointee().is_some()
                || self.base.type_.box_target().is_some()
                || self.base.type_.has_inference_variables()
            {
                return Ok(None);
            }
            let step = match deref_lookup(
                context,
                &self.base.type_,
                self.is_mutable_place,
                DerefPurpose::Explicit,
                &self.span,
            )? {
                TypeDerefInfo::Step(step) => step,
                // The type derefs, just not mutably. `resolve` asks for the shared
                // version, so it has no complaint to make and this is the only place
                // that can say what is actually wrong.
                TypeDerefInfo::NoDerefMut => bail!(Error::new(
                    ErrorId::DerefMutFailed,
                    &self.span,
                    format!(
                        "{} cannot be dereferenced as mutable",
                        self.base.type_.description_for_error()
                    ),
                    "`DerefMut` is not implemented",
                    context.error_level,
                )),
                // `resolve` reports the missing impl, so that it is reported once, at
                // the right strength, pointing at the `*`.
                _ => return Ok(None),
            };
            tracing::trace!("dispatching deref to `impl Deref for {}`", self.base.type_);
            return Ok(Some(
                deref_step_to_expression(
                    context,
                    (*self.base).clone(),
                    &step,
                    self.is_mutable_place,
                    &self.span,
                )?
                .kind,
            ));
        }

        let (trait_path, method_name) = unary_op_to_trait(&self.op, context.error_level)?;

        let trait_instance = TraitInstance::new(
            context
                .definitions
                .item_graph
                .trait_item(trait_path)?
                .clone(),
            Vec::new(),
        );
        let trait_impl = context
            .definitions
            .all_trait_impls(&self.base.type_)
            .find(|impl_| impl_.trait_instance() == &trait_instance);
        let Some(trait_impl) = trait_impl else {
            bail!(Error::new(
                ErrorId::MissingOperatorTraitImplementation,
                &self.op,
                format!(
                    "trait `{}` is not implemented for {}",
                    trait_instance,
                    self.base.type_.description_for_error()
                ),
                "unsupported operator",
                context.error_level,
            ));
        };
        // Missing method here is an internal error because we validate the impl
        // before adding it to `package.trait_impls`.
        let method = trait_impl
            .resolved(context.definitions, context.error_level)?
            .method(&Ident::new(
                method_name,
                self.op.span().clone().into_owned(),
            ))
            .with_context(context.error_level, || {
                format!(
                    "missing method {:?} in well known trait {:?}",
                    method_name, trait_path.ident
                )
            })?
            .clone();

        tracing::trace!(
            "dispatching unary operator to `impl {} for {}`",
            trait_instance,
            self.base.type_,
        );
        Ok(Some(
            CallExpression::from_method(
                &method,
                vec![(*self.base).clone()],
                &self.span,
                &self.op.span(),
                &self.span,
                false,
                None,
                context,
            )?
            .into(),
        ))
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context)?),
            is_mutable_place: self.is_mutable_place,
            op: self.op.clone(),
            span: self.span.clone(),
        })
    }
}
