use {
    crate::{
        definitions::{SubstitutionContext, TraitInstance},
        error::{Context, Error, ErrorId, Result, ResultCollector, WithErrSpan},
        operators::{OperandMode, binary_op_to_trait, is_compound_assign},
        packages::TraitRequest,
        scoped,
        type_::Type,
        type_check::{
            context::{AnalysisContext, MAX_STRENGTH},
            expression::{CallExpression, Expression},
        },
    },
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::{BinOp, Ident, spanned::Spanned},
};

// Temporary representation, should be promoted to `CallExpression`.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct BinaryExpression {
    pub left: Box<Expression>,
    pub right: Box<Expression>,
    pub op: syn::BinOp,
    pub span: Span,
}

impl BinaryExpression {
    pub fn new(
        span: &Span,
        op: &syn::BinOp,
        left: &scoped::Expr,
        right: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let mut left = Expression::new(left, context)?;
        if is_compound_assign(op) {
            // `x += 1` writes through `x`, so -- as with `x = 1` -- that is what makes it a
            // mutable place. Only the operators that assign mark it: `x + 1` reads `x`.
            left.mark_mutable_place();
        }
        Ok(Self {
            left: Box::new(left),
            right: Box::new(Expression::new(right, context)?),
            op: op.clone(),
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        results.add(self.left.resolve(context));
        // The right operand is constrained by the impls of the left one, so a literal in
        // it must wait for that type rather than let the numeric fallback default it.
        let outer_defer_numeric_fallback = context.defer_numeric_fallback;
        context.defer_numeric_fallback =
            outer_defer_numeric_fallback || self.left.type_.has_inference_variables();
        results.add(self.right.resolve(context));
        context.defer_numeric_fallback = outer_defer_numeric_fallback;
        if matches!(&self.op, syn::BinOp::And(_) | syn::BinOp::Or(_)) {
            results.add(context.equalize_types(
                &self.left.type_,
                &self.left.span,
                &Type::BOOL,
                None,
            ));
            results.add(context.equalize_types(
                &self.right.type_,
                &self.right.span,
                &Type::BOOL,
                None,
            ));
            results.add(context.equalize_types(self_type, &self.span, &Type::BOOL, None));
            return results.into();
        }
        let Some((trait_path, _method_name, operand_mode)) =
            results.add_value(binary_op_to_trait(&self.op, context.error_level))
        else {
            return results.into();
        };
        match self.op {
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
            | syn::BinOp::Shr(_)
            | syn::BinOp::AddAssign(_)
            | syn::BinOp::SubAssign(_)
            | syn::BinOp::MulAssign(_)
            | syn::BinOp::DivAssign(_)
            | syn::BinOp::RemAssign(_)
            | syn::BinOp::BitXorAssign(_)
            | syn::BinOp::BitAndAssign(_)
            | syn::BinOp::BitOrAssign(_)
            | syn::BinOp::ShlAssign(_)
            | syn::BinOp::ShrAssign(_) => {
                // `x += 1` writes through `x` and evaluates to nothing, while `x + 1`
                // evaluates to the sum. Everything below is shared: `AddAssign<Rhs>` takes
                // the right operand as its one generic argument, exactly as `Add<Rhs>` does,
                // so the same impl lookup infers the right operand for both.
                if operand_mode == OperandMode::AssignInPlace {
                    results.add(context.equalize_types(self_type, &self.span, &Type::UNIT, None));
                }
                if context.strength >= 1 {
                    // Inferring the left operand from the result only applies to the
                    // value-producing operators; for a compound assignment the result is
                    // `()`, which is not numeric, so this is already a no-op.
                    if self
                        .left
                        .type_
                        .as_numeric()
                        .is_some_and(|n| n.is_unknown_integer())
                        && self_type.as_numeric().is_some_and(|n| n.is_known_integer())
                    {
                        results.add(context.equalize_types(
                            &self.left.type_,
                            &self.left.span,
                            self_type,
                            Some(&self.span),
                        ));
                    }
                    // A literal on the left with a number of its kind on the right is a
                    // primitive operation, and every primitive impl returns `Self` -- shifts
                    // too, whatever integer the right side is. Saying so before an impl is
                    // picked lets the type flow both ways: in `(1 << b) - 1` returning
                    // `u32`, the outer result is what types the inner literal.
                    if operand_mode != OperandMode::AssignInPlace
                        && let Some(left) = self.left.type_.as_numeric()
                        && let Some(right) = self.right.type_.as_numeric()
                        && ((left.is_unknown_integer()
                            && (right.is_unknown_integer() || right.is_known_integer()))
                            || (left.is_unknown_float()
                                && (right.is_unknown_float() || right.is_known_float())))
                    {
                        results.add(context.equalize_types(
                            self_type,
                            &self.span,
                            &self.left.type_,
                            Some(&self.left.span),
                        ));
                    }
                    // A literal on the left with a typed number on the right: of all the
                    // numeric types, only the one on the right implements the operator for
                    // it (`u64: Add<u64>`, `u64: Add<&u64>`), so that is what the literal is.
                    // Without this, the numeric fallback would make it `i32` and `10 + x`
                    // would fail where `x + 10` works. Shifts are the exception: every
                    // integer shifts by every other, so the right side says nothing.
                    if !matches!(
                        self.op,
                        syn::BinOp::Shl(_)
                            | syn::BinOp::Shr(_)
                            | syn::BinOp::ShlAssign(_)
                            | syn::BinOp::ShrAssign(_)
                    ) && let Some(left) = self.left.type_.as_numeric()
                    {
                        let right_type = match self.right.type_.as_ref_type() {
                            Some(ref_type) => ref_type.target(),
                            None => &self.right.type_,
                        };
                        if let Some(right) = right_type.as_numeric()
                            && ((left.is_unknown_integer() && right.is_known_integer())
                                || (left.is_unknown_float() && right.is_known_float()))
                        {
                            let right_type = right_type.clone();
                            results.add(context.equalize_types(
                                &self.left.type_,
                                &self.left.span,
                                &right_type,
                                Some(&self.right.span),
                            ));
                        }
                    }
                    // Searching for an impl or a bound that can settle the right operand type.
                    let bounds = context
                        .knowns
                        .trait_impls(&self.left.type_)
                        .into_iter()
                        .filter(|instance| instance.trait_().trait_path() == trait_path)
                        .collect_vec();
                    let instances = if bounds.is_empty() {
                        context
                            .definitions
                            .trait_impls(
                                &self.left.type_,
                                TraitRequest::Path(trait_path),
                                context.knowns,
                                context.error_level,
                            )
                            .or_err_span(&self.op.span())
                            // NOTE: `BinaryExpression::promote` will return a better error if the
                            // trait impl is missing, so we should ignore the error here.
                            .ok()
                            .into_iter()
                            .flatten()
                            .map(|impl_| impl_.trait_instance().clone())
                            .collect_vec()
                    } else {
                        bounds
                    };
                    let instances = instances
                        .into_iter()
                        .filter(|instance| {
                            if self
                                .right
                                .type_
                                .as_numeric()
                                .is_some_and(|n| n.is_unknown_integer())
                            {
                                instance.params().first().is_some_and(|arg| {
                                    arg.as_type()
                                        .and_then(|t| t.as_numeric())
                                        .is_some_and(|arg| arg.is_known_integer())
                                })
                            } else {
                                true
                            }
                        })
                        .collect_vec();
                    if instances.len() == 1 {
                        let param_type = results.add_value(instances[0].params().first().context(
                            context.error_level,
                            "missing generic arg in binary operator trait",
                        ));

                        if let Some(param_type) = param_type {
                            let param_type = results.add_value(param_type.as_type().context(
                                context.error_level,
                                "missing generic arg in binary operator trait",
                            ));
                            if let Some(param_type) = param_type {
                                // Ignore error: if type doesn't match, it should manifest as
                                // missing trait impl.
                                let _ = context.equalize_types(
                                    &self.right.type_,
                                    &self.right.span,
                                    param_type,
                                    Some(&self.span),
                                );
                            }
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
                    &self.right.span,
                    &self.left.type_,
                    Some(&self.left.span),
                ));
                results.add(context.equalize_types(self_type, &self.span, &Type::BOOL, None));
            }
            _ => results.add(Err(Error::new(
                ErrorId::Internal,
                &self.op.span(),
                "unknown operator",
                "unknown operator",
                context.error_level,
            ))),
        }

        results.into()
    }

    pub fn promote(&self, context: &mut AnalysisContext<'_>) -> Result<Option<CallExpression>> {
        if matches!(self.op, BinOp::And(_) | BinOp::Or(_)) {
            return Ok(None);
        }

        // Binding the call to whatever impl happens to match a half-inferred type would
        // commit to it; wait for the type instead. An unsuffixed literal is still
        // `_integer_` here, and the only impl that matches it is a blanket one.
        if self.left.type_.has_inference_variables() {
            return Ok(None);
        }
        // The same goes for a right operand of which nothing is known yet, while anything
        // else may still settle it. Once nothing else makes progress, the impls are
        // left to decide. An unsuffixed literal is not waited for: an impl is what gives it
        // a type before the numeric fallback would.
        if matches!(self.right.type_, Type::Unknown(_) | Type::Infer)
            && context.strength < MAX_STRENGTH
        {
            return Ok(None);
        }

        let (trait_path, method_name, operand_mode) =
            binary_op_to_trait(&self.op, context.error_level)?;

        let trait_instance = TraitInstance::new(
            context
                .definitions
                .item_graph
                .trait_item(trait_path)?
                .clone(),
            vec![self.right.type_.clone().into()],
        );

        let method_ident = Ident::new(method_name, self.op.span().clone().into_owned());

        let method = if context
            .knowns
            .trait_impls(&self.left.type_)
            .contains(&trait_instance)
        {
            trait_instance
                .definition(context.definitions, context.knowns, context.error_level)?
                .item(&method_ident)?
                .as_method()
                .context(context.error_level, "trait item is not a method")?
                .clone()
        } else {
            context
                .definitions
                .trait_impl(
                    &self.left.type_,
                    TraitRequest::Instance(&trait_instance),
                    context.knowns,
                    context.error_level,
                )
                .or_err_span(&self.op.span())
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
        let arguments = match operand_mode {
            OperandMode::ByValue => vec![(*self.left).clone(), (*self.right).clone()],
            OperandMode::ByRef => vec![
                Expression::new_reference((*self.left).clone(), false),
                Expression::new_reference((*self.right).clone(), false),
            ],
            // `fn add_assign(&mut self, rhs: Rhs)`: the place is handed over by `&mut`,
            // the operand by value. `new` already marked the place mutable.
            OperandMode::AssignInPlace => vec![
                Expression::new_reference((*self.left).clone(), true),
                (*self.right).clone(),
            ],
        };
        let op_span = self.op.span().into_owned();
        Ok(Some(CallExpression::from_method(
            &method, arguments, &self.span, &op_span, &self.span, false, None, context,
        )?))
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            left: Box::new(self.left.substitute_params(context)?),
            right: Box::new(self.right.substitute_params(context)?),
            op: self.op.clone(),
            span: self.span.clone(),
        })
    }
}
