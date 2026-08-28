use {
    crate::{
        analysis::{
            context::AnalysisContext,
            expression::{CallExpression, Expression},
        },
        bail,
        context::InterpreterContext,
        definitions::TraitInstance,
        error::{Context, Error, ErrorId, ErrorLevel, Result, ResultCollector},
        execution::{ExecutionContext, ExpressionOutput, ExpressionOutput2},
        operators::unary_op_to_trait,
        pass_control_flow, pass_control_flow2,
        type_::Type,
        value::{DeferredDeref, ValueBox},
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::borrow::Cow,
    syn::{Ident, UnOp, spanned::Spanned},
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynExprUnary {
    Regular(syn::ExprUnary),
    AutoDeref(syn::Expr),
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
}

// Temporary representation, should be promoted to `CallExpression`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnaryExpression {
    pub base: Box<Expression>,
    pub syn_repr: SynExprUnary,
}

impl UnaryExpression {
    pub fn new(syn_repr: syn::ExprUnary, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            syn_repr: syn_repr.into(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.base.resolve(context));
        //let (trait_path, _method_name) = unary_op_to_trait(&self.syn_repr.op)?;
        match self.syn_repr.op() {
            syn::UnOp::Deref(_) => {
                if self.base.type_.is_ref_or_ref_mut() {
                    results.add(context.equalize_types(
                        &self.base.type_,
                        &self.base.syn_repr.span(),
                        &if self.base.type_.is_ref_mut() {
                            Type::RefMut {
                                target: Box::new(self_type.clone()),
                            }
                        } else {
                            Type::Ref {
                                target: Box::new(self_type.clone()),
                            }
                        },
                        Some(&self.syn_repr.span()),
                    ));
                } else if !self.base.type_.is_unknown() || context.ensure_full_resolution {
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
            _ => results.add(Err(Error::new_spanless(
                ErrorId::Internal,
                "unknown unary operator",
                context.error_level,
            ))),
        }
        results.into()
    }

    pub fn promote(&self, context: &mut AnalysisContext<'_>) -> Result<Option<CallExpression>> {
        if matches!(self.syn_repr.op(), UnOp::Deref(_)) {
            // TODO: we should promote derefs that use real `Deref` trait impl.
            return Ok(None);
        }

        let (trait_path, method_name) =
            unary_op_to_trait(&self.syn_repr.op(), context.error_level)?;

        let trait_instance = TraitInstance::new(
            context.interpreter.scopes.trait_item(trait_path)?.clone(),
            Vec::new(),
        );
        let trait_impl = context
            .interpreter
            .scopes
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
            .resolved(context.interpreter, context.error_level)?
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
        Ok(Some(CallExpression::from_method(
            &method,
            vec![(*self.base).clone()],
            self.syn_repr.clone(),
            context,
        )?))
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        // `!` and `-` were promoted to trait method calls during analysis; `*` is not,
        // because it is not dispatched through `Deref` yet.
        if !matches!(self.syn_repr.op(), UnOp::Deref(_)) {
            bail!(
                context.error_level,
                "unary operator was not resolved during analysis"
            );
        }
        let source = pass_control_flow!(self.base.execute(context)?);
        Ok(ExpressionOutput::Value(ValueBox::new(DeferredDeref::new(
            source,
        ))))
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        // `!` and `-` were promoted to trait method calls during analysis; `*` is not,
        // because it is not dispatched through `Deref` yet.
        if !matches!(self.syn_repr.op(), UnOp::Deref(_)) {
            bail!(
                context.error_level,
                "unary operator was not resolved during analysis"
            );
        }
        let source = pass_control_flow2!(self.base.execute2(context)?);
        // The expression wasn't promoted to a trait method call, so
        // we assume that source is a plain reference or pointer.
        let addr = source.load_value::<usize>()?;
        let len = context
            .self_type
            .context(ErrorLevel::Detailed, "missing self_type")?
            .byte_size(context.interpreter, &self.syn_repr.span())?;
        let output = context.interpreter.memory.load_ref(addr, len)?;
        Ok(ExpressionOutput2::Value(output))
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(
                self.base
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
