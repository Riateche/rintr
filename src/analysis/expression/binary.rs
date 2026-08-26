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
        execution::{ExecutionContext, ExpressionOutput, ExpressionOutput2, bool_value},
        operators::binary_op_to_trait,
        pass_control_flow, pass_control_flow2,
        scopes::TraitRequest,
        type_::Type,
        value::ValueBox,
    },
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::{BinOp, Ident, spanned::Spanned},
};

// Temporary representation, should be promoted to `CallExpression`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BinaryExpression {
    pub left: Box<Expression>,
    pub right: Box<Expression>,
    pub syn_repr: syn::ExprBinary,
}

impl BinaryExpression {
    pub fn new(syn_repr: syn::ExprBinary, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            left: Box::new(Expression::new((*syn_repr.left).clone(), context)?),
            right: Box::new(Expression::new((*syn_repr.right).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.left.resolve(context));
        results.add(self.right.resolve(context));
        if matches!(&self.syn_repr.op, syn::BinOp::And(_) | syn::BinOp::Or(_)) {
            results.add(context.equalize_types(
                &self.left.type_,
                &self.left.syn_repr.span(),
                &Type::BOOL,
                None,
            ));
            results.add(context.equalize_types(
                &self.right.type_,
                &self.right.syn_repr.span(),
                &Type::BOOL,
                None,
            ));
            results.add(context.equalize_types(
                self_type,
                &self.syn_repr.span(),
                &Type::BOOL,
                None,
            ));
            return results.into();
        }
        let Some((trait_path, _method_name, _take_ref)) =
            results.add_value(binary_op_to_trait(&self.syn_repr.op, context.error_level))
        else {
            return results.into();
        };
        match self.syn_repr.op {
            syn::BinOp::And(_) | syn::BinOp::Or(_) => {}

            syn::BinOp::Add(_)
            | syn::BinOp::Sub(_)
            | syn::BinOp::Mul(_)
            | syn::BinOp::Div(_)
            | syn::BinOp::Rem(_)
            | syn::BinOp::BitXor(_)
            | syn::BinOp::BitAnd(_)
            | syn::BinOp::BitOr(_)
            | syn::BinOp::Shl(_)
            | syn::BinOp::Shr(_) => {
                if context.strength >= 1 {
                    if self
                        .left
                        .type_
                        .as_numeric()
                        .is_some_and(|n| n.is_unknown_integer())
                        && self_type.as_numeric().is_some_and(|n| n.is_known_integer())
                    {
                        results.add(context.equalize_types(
                            &self.left.type_,
                            &self.left.syn_repr.span(),
                            self_type,
                            Some(&self.syn_repr.span()),
                        ));
                    }
                    let impls = context
                        .interpreter
                        .scopes
                        .trait_impls(
                            context.interpreter,
                            &self.left.type_,
                            TraitRequest::Path(trait_path),
                            &self.syn_repr.op.span(),
                            context.error_level,
                        )
                        // NOTE: `BinaryExpression::promote` will return a better error if the trait impl
                        // is missing, so we should ignore the error here.
                        .ok()
                        .into_iter()
                        .flatten()
                        .filter(|impl_| {
                            if self
                                .right
                                .type_
                                .as_numeric()
                                .is_some_and(|n| n.is_unknown_integer())
                            {
                                impl_
                                    .trait_instance()
                                    .arguments()
                                    .first()
                                    .is_some_and(|arg| {
                                        arg.as_numeric().is_some_and(|arg| arg.is_known_integer())
                                    })
                            } else {
                                true
                            }
                        })
                        .collect_vec();
                    if impls.len() == 1 {
                        let arg_type = results.add_value(
                            impls[0].trait_instance().arguments().first().context(
                                context.error_level,
                                "missing generic arg in binary operator trait",
                            ),
                        );
                        if let Some(arg_type) = arg_type {
                            // Ignore error: if type doesn't match, it should manifest as
                            // missing trait impl.
                            let _ = context.equalize_types(
                                &self.right.type_,
                                &self.right.syn_repr.span(),
                                arg_type,
                                Some(&self.syn_repr.span()),
                            );
                        }
                    }
                }
            }
            syn::BinOp::Eq(_)
            | syn::BinOp::Lt(_)
            | syn::BinOp::Le(_)
            | syn::BinOp::Ne(_)
            | syn::BinOp::Ge(_)
            | syn::BinOp::Gt(_) => {
                results.add(context.equalize_types(
                    &self.right.type_,
                    &self.right.syn_repr.span(),
                    &self.left.type_,
                    Some(&self.left.syn_repr.span()),
                ));
                results.add(context.equalize_types(
                    self_type,
                    &self.syn_repr.span(),
                    &Type::BOOL,
                    None,
                ));
            }
            syn::BinOp::AddAssign(_)
            | syn::BinOp::SubAssign(_)
            | syn::BinOp::MulAssign(_)
            | syn::BinOp::DivAssign(_)
            | syn::BinOp::RemAssign(_)
            | syn::BinOp::BitXorAssign(_)
            | syn::BinOp::BitAndAssign(_)
            | syn::BinOp::BitOrAssign(_)
            | syn::BinOp::ShlAssign(_)
            | syn::BinOp::ShrAssign(_) => {
                results.add(context.equalize_types(
                    self_type,
                    &self.syn_repr.span(),
                    &Type::UNIT,
                    None,
                ));
            }
            _ => results.add(Err(Error::new_spanless(
                ErrorId::Internal,
                "unknown operator",
                context.error_level,
            ))),
        }

        results.into()
    }

    pub fn promote(&self, context: &mut AnalysisContext<'_>) -> Result<Option<CallExpression>> {
        if matches!(self.syn_repr.op, BinOp::And(_) | BinOp::Or(_)) {
            return Ok(None);
        }

        if self.left.type_.is_unknown() {
            return Ok(None);
        }

        let (trait_path, method_name, take_ref) =
            binary_op_to_trait(&self.syn_repr.op, context.error_level)?;

        let trait_instance = TraitInstance::new(
            context.interpreter.scopes.trait_item(trait_path)?.clone(),
            vec![self.right.type_.clone()],
        );

        let method_ident = Ident::new(method_name, self.syn_repr.op.span().clone().into_owned());

        let method = if context
            .interpreter
            .scopes
            .bounds(&context.scope_path)?
            .trait_impls(&self.left.type_)
            .contains(&trait_instance)
        {
            trait_instance
                .definition(
                    context.interpreter,
                    &self.syn_repr.op.span(),
                    context.error_level,
                )?
                .item(&method_ident)?
                .as_method()
                .context(context.error_level, "trait item is not a method")?
                .clone()
        } else {
            context
                .interpreter
                .scopes
                .trait_impl(
                    context.interpreter,
                    &self.left.type_,
                    TraitRequest::Instance(&trait_instance),
                    &self.syn_repr.op.span(),
                    context.error_level,
                )
                .map_err(|err| err.with_secondary_message(Some("unsupported operator".into())))?
                // Missing method here is an internal error because we validate the impl
                // before adding it to `package.trait_impls`.
                .method(&method_ident)
                .with_context(context.error_level, || {
                    format!(
                        "missing method {:?} in well known trait {:?}",
                        method_name, trait_path.ident
                    )
                })?
                .clone()
        };

        tracing::trace!(
            "dispatching binary operator to `impl {} for {}`",
            trait_instance,
            self.left.type_,
        );
        let arguments = if take_ref {
            vec![
                Expression::new_reference((*self.left).clone(), false),
                Expression::new_reference((*self.right).clone(), false),
            ]
        } else {
            vec![(*self.left).clone(), (*self.right).clone()]
        };
        Ok(Some(CallExpression::from_method(
            &method,
            arguments,
            self.syn_repr.clone(),
            context,
        )?))
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        // Every other operator was promoted to a trait method call during analysis.
        // `&&` and `||` stay here because they short-circuit and cannot be overloaded.
        let is_and = match self.syn_repr.op {
            BinOp::And(_) => true,
            BinOp::Or(_) => false,
            _ => bail!(
                context.error_level,
                "binary operator was not resolved during analysis"
            ),
        };
        let left = pass_control_flow!(self.left.execute(context)?);
        let left = bool_value(&left, &self.syn_repr.left, context.error_level)?;
        if left != is_and {
            return Ok(ExpressionOutput::Value(ValueBox::new(left)));
        }
        let right = pass_control_flow!(self.right.execute(context)?);
        let right = bool_value(&right, &self.syn_repr.right, context.error_level)?;
        Ok(ExpressionOutput::Value(ValueBox::new(right)))
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        // Every other operator was promoted to a trait method call during analysis.
        // `&&` and `||` stay here because they short-circuit and cannot be overloaded.
        let is_and = match self.syn_repr.op {
            BinOp::And(_) => true,
            BinOp::Or(_) => false,
            _ => bail!(
                context.error_level,
                "binary operator was not resolved during analysis"
            ),
        };
        let left = pass_control_flow2!(self.left.execute2(context)?);
        let left_bool = left.load_value::<bool>()?;
        if left_bool != is_and {
            return Ok(ExpressionOutput2::Value(left));
        }
        self.right.execute2(context)
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            left: Box::new(
                self.left
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            right: Box::new(
                self.right
                    .substitute_params(context, span, mapping, error_level)?,
            ),
            syn_repr: self.syn_repr.clone(),
        })
    }
}
