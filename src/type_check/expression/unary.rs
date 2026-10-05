use {
    crate::{
        bail,
        definitions::{SubstitutionContext, TraitInstance},
        error::{Context, Error, ErrorId, Result, ResultCollector},
        operators::unary_op_to_trait,
        type_::{RefType, Type},
        type_check::{
            context::AnalysisContext,
            expression::{
                CallExpression, Expression, ExpressionKind,
                deref::{DerefPurpose, TypeDerefInfo, deref_lookup, deref_step_to_expression},
            },
        },
    },
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::borrow::Cow,
    std::sync::Arc,
    syn::{Ident, UnOp, spanned::Spanned},
};

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynExprUnary {
    Regular(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ExprUnary>,
    ),
    AutoDeref(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::Expr>,
    ),
}

impl SynExprUnary {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynExprUnary::Regular(expr) => expr.span(),
            SynExprUnary::AutoDeref(expr) => expr.span(),
        }
    }
    pub fn op(&self) -> syn::UnOp {
        match self {
            SynExprUnary::Regular(expr) => expr.op.clone(),
            SynExprUnary::AutoDeref(_) => syn::UnOp::Deref(Default::default()),
        }
    }

    /// Where to point at when the operator itself is at fault.
    ///
    /// Not `op().span()`: a compiler-inserted deref has no token of its own, and the one
    /// [`Self::op`] fabricates for it carries `Span::call_site()`.
    pub fn op_span(&self) -> Cow<'_, Span> {
        match self {
            SynExprUnary::Regular(expr) => expr.op.span(),
            SynExprUnary::AutoDeref(expr) => expr.span(),
        }
    }
}

// Temporary representation, should be promoted to `CallExpression`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnaryExpression {
    pub base: Box<Expression>,
    /// Whether this deref is written through, so it needs `DerefMut` rather than `Deref`.
    ///
    /// Only meaningful for `*`. Decided by where the expression sits rather than by any
    /// type, so it is set once at construction by whoever owns the place -- see
    /// [`Expression::mark_mutable_place`].
    pub is_mutable_place: bool,
    pub syn_repr: SynExprUnary,
}

impl UnaryExpression {
    pub fn new(syn_repr: syn::ExprUnary, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            is_mutable_place: false,
            syn_repr: Arc::new(syn_repr).into(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.base.resolve(context));
        //let (trait_path, _method_name) = unary_op_to_trait(&self.syn_repr.op)?;
        match self.syn_repr.op() {
            syn::UnOp::Deref(_) => {
                if self.base.type_.is_ref() {
                    results.add(context.equalize_types(
                        &self.base.type_,
                        &self.base.syn_repr.span(),
                        &RefType::new(self_type.clone(), self.base.type_.is_ref_mut()).into(),
                        Some(&self.syn_repr.span()),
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
                        &self.syn_repr.span(),
                    ));
                    if let Some(type_deref_info) = type_deref_info {
                        match type_deref_info {
                            TypeDerefInfo::Step(step) => {
                                results.add(context.equalize_types(
                                    self_type,
                                    &self.syn_repr.span(),
                                    &step.target,
                                    Some(&self.base.syn_repr.span()),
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
                                    &self.syn_repr.span(),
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
                        &self.base.syn_repr.span(),
                        self_type,
                        Some(&self.syn_repr.span()),
                    ));
                }
            }
            _ => results.add(Err(Error::new(
                ErrorId::Internal,
                &self.syn_repr.op(),
                "unknown unary operator",
                "unknown operator",
                context.error_level,
            ))),
        }
        results.into()
    }

    pub fn promote(&self, context: &mut AnalysisContext<'_>) -> Result<Option<ExpressionKind>> {
        if matches!(self.syn_repr.op(), UnOp::Deref(_)) {
            // A reference and a raw pointer both dereference without a trait, which is
            // what `deref_lookup` calls a built-in step -- and a built-in step is not a
            // promotion at all: `resolve` has already taken the type from it, and
            // rebuilding the node here would only hand back the node we started with, as
            // progress, on every pass. The second guard covers the pass right after this
            // one promoted: the call we produced is typed `&Target`, but an operand's type
            // only catches up on the next iteration, so without it we would promote our
            // own output.
            if self.base.type_.pointee().is_some() || self.base.type_.has_inference_variables() {
                return Ok(None);
            }
            let step = match deref_lookup(
                context,
                &self.base.type_,
                self.is_mutable_place,
                DerefPurpose::Explicit,
                &self.syn_repr.span(),
            )? {
                TypeDerefInfo::Step(step) => step,
                // The type derefs, just not mutably. `resolve` asks for the shared
                // version, so it has no complaint to make and this is the only place
                // that can say what is actually wrong.
                TypeDerefInfo::NoDerefMut => bail!(Error::new(
                    ErrorId::DerefMutFailed,
                    &self.syn_repr.span(),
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
                    self.syn_repr.clone(),
                )?
                .kind,
            ));
        }

        let (trait_path, method_name) =
            unary_op_to_trait(&self.syn_repr.op(), context.error_level)?;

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
                &self.syn_repr.op(),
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
                self.syn_repr.op().span().clone().into_owned(),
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
                self.syn_repr.clone(),
                context,
            )?
            .into(),
        ))
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context)?),
            is_mutable_place: self.is_mutable_place,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
