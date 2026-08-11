use {
    crate::{
        analysis::{
            Block, Literal, LocalBindingIdent, ParameterDependentConst, ParameterDependentMethod,
            StructOrVariantDefinition, function::FunctionAnalysisContext, pattern::Pattern,
        },
        bail,
        definitions::{
            ConstDefinition, FieldsDefinitionKind, FunctionDefinition, MethodDefinition,
            StructDefinition, TraitInstance,
        },
        error::{Context, Error, ErrorId, Result, ResultCollector, unsupported},
        executor::{binary_op_to_trait, find_matching_method, member_text, unary_op_to_trait},
        name_resolver::{
            PathContext, ValueDefinition, resolve_path_as_struct_variant_or_union,
            resolve_path_as_value_definition,
        },
        operators::WELL_KNOWN_TRAITS,
        scope_path::ScopePathComponent,
        scopes::TraitRequest,
        type_::{FloatType, FnType, IntegerType, NumericType, TupleType, Type},
    },
    cadd::convert::IntoType,
    derive_more::From,
    itertools::Itertools,
    proc_macro2::Span,
    std::{borrow::Cow, iter::once},
    syn::{BinOp, Ident, UnOp, spanned::Spanned},
};

#[derive(Debug, Clone, From)]
pub enum ExpressionKind {
    Array(ArrayExpression),
    Assign(AssignExpression),
    Block(BlockExpression),
    Break(BreakExpression),
    Call(CallExpression),
    Cast(CastExpression),
    Continue(syn::ExprContinue),
    FieldAccess(FieldAccessExpression),
    ForLoop(ForLoopExpression),
    // Preseved to track attributes.
    Group(GroupExpression),
    Parenthesized(ParenthesizedExpression),

    Loop(LoopExpression),
    If(IfExpression),
    Literal(LiteralExpression),
    Match(MatchExpression),
    FunctionPointer(FunctionPointerExpression),
    LocalBindingValue(LocalBindingValueExpression),
    UnitStructOrVariantValue(UnitStructOrVariantValueExpression),
    Const(ConstExpression),
    Range(RangeExpression),
    Reference(ReferenceExpression),
    Return(ReturnExpression),
    StructOrVariant(StructOrVariantExpression),
    Tuple(TupleExpression),
    WhileLoop(WhileLoopExpression),
    // `BinaryExpression`, `UnaryExpression`, `IndexExpression`, `MethodCallExpression`
    // should be replaced with `CallExpression` + `FunctionPointerExpression` (as `callable` field).
    Binary(BinaryExpression),
    Unary(UnaryExpression),
    Index(IndexExpression),
    MethodCall(MethodCallExpression),
}

#[derive(Debug, Clone)]
pub struct Expression {
    pub kind: ExpressionKind,
    pub type_: Type,
    pub syn_repr: syn::Expr,
}

impl Expression {
    pub fn new(syn_repr: syn::Expr, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        let expr = Self {
            kind: match &syn_repr {
                syn::Expr::Array(expr) => ArrayExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Assign(expr) => AssignExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Async(expr) => bail!(unsupported(expr, "async", context.error_level)),
                syn::Expr::Await(expr) => bail!(unsupported(expr, "await", context.error_level)),
                syn::Expr::Binary(expr) => BinaryExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Block(expr) => BlockExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Break(expr) => BreakExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Call(expr) => CallExpression::from_call(expr.clone(), context)?.into(),
                syn::Expr::Cast(expr) => CastExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Closure(expr) => {
                    bail!(unsupported(expr, "closure", context.error_level))
                }
                syn::Expr::Const(expr) => BlockExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Continue(expr) => expr.clone().into(),
                syn::Expr::Field(expr) => FieldAccessExpression::new(expr.clone(), context)?.into(),
                syn::Expr::ForLoop(expr) => ForLoopExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Group(expr) => GroupExpression::new(expr.clone(), context)?.into(),
                syn::Expr::If(expr) => IfExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Index(expr) => IndexExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Infer(expr) => {
                    bail!(unsupported(expr, "const generics", context.error_level))
                }
                syn::Expr::Let(_expr) => bail!(context.error_level, "unexpected let expression"),
                syn::Expr::Lit(expr) => LiteralExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Loop(expr) => LoopExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Macro(_expr) => {
                    // TODO: reject macros at this stage
                    BlockExpression::new(
                        syn::ExprBlock {
                            attrs: Vec::new(),
                            label: None,
                            block: syn::Block {
                                brace_token: Default::default(),
                                stmts: Vec::new(),
                            },
                        },
                        context,
                    )?
                    .into()
                }
                syn::Expr::Match(expr) => MatchExpression::new(expr.clone(), context)?.into(),
                syn::Expr::MethodCall(expr) => {
                    MethodCallExpression::new(expr.clone(), context)?.into()
                }
                syn::Expr::Paren(expr) => {
                    ParenthesizedExpression::new(expr.clone(), context)?.into()
                }
                syn::Expr::Path(expr) => parse_path_expression(expr.clone(), context)?,
                syn::Expr::Range(expr) => RangeExpression::new(expr.clone(), context)?.into(),
                syn::Expr::RawAddr(expr) => {
                    bail!(unsupported(
                        expr,
                        "raw addr expression",
                        context.error_level
                    ))
                }
                syn::Expr::Reference(expr) => {
                    ReferenceExpression::new(expr.clone(), context)?.into()
                }
                syn::Expr::Repeat(expr) => {
                    bail!(unsupported(expr, "repeat expression", context.error_level))
                }
                syn::Expr::Return(expr) => ReturnExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Struct(expr) => {
                    StructOrVariantExpression::new(expr.clone(), context)?.into()
                }
                syn::Expr::Try(expr) => {
                    bail!(unsupported(expr, "? operator", context.error_level))
                }
                syn::Expr::TryBlock(expr) => {
                    bail!(unsupported(expr, "unstable try block", context.error_level))
                }
                syn::Expr::Tuple(expr) => TupleExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Unary(expr) => UnaryExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Unsafe(expr) => BlockExpression::new(expr.clone(), context)?.into(),
                syn::Expr::While(expr) => WhileLoopExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Yield(expr) => bail!(unsupported(
                    expr,
                    "unstable yield expression",
                    context.error_level
                )),
                syn::Expr::Verbatim(_) | _ => {
                    bail!(unsupported(&syn_repr, "expression", context.error_level))
                }
            },
            type_: Type::Unknown(context.create_unknown_type()),
            syn_repr,
        };
        Ok(expr)
    }

    pub fn new_reference(target: Expression, is_mutable: bool) -> Self {
        Expression {
            type_: if is_mutable {
                Type::RefMut {
                    target: Box::new(target.type_.clone()),
                }
            } else {
                Type::Ref {
                    target: Box::new(target.type_.clone()),
                }
            },
            syn_repr: target.syn_repr.clone(),
            kind: ExpressionKind::Reference(ReferenceExpression {
                syn_repr: SynReference::MethodReceiver {
                    receiver_expression: target.syn_repr.clone(),
                    is_mutable,
                },
                base: Box::new(target),
            }),
        }
    }

    pub fn type_(&self) -> &Type {
        &self.type_
    }

    fn promote(&mut self, context: &mut FunctionAnalysisContext<'_>) -> Result<()> {
        match &self.kind {
            ExpressionKind::Binary(expression) => {
                if let Some(output) = expression.promote(context)? {
                    self.kind = output.into();
                    *context.had_progress = true;
                }
            }
            ExpressionKind::Unary(expression) => {
                if let Some(output) = expression.promote(context)? {
                    self.kind = output.into();
                    *context.had_progress = true;
                }
            }
            ExpressionKind::Index(_) => {
                // TODO: impl index
            }
            ExpressionKind::MethodCall(expression) => {
                let output = expression.promote(context)?;
                self.kind = output.into();
                *context.had_progress = true;
            }
            _ => {}
        }
        Ok(())
    }

    pub fn resolve(&mut self, context: &mut FunctionAnalysisContext<'_>) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        if context.strength >= 2 {
            results.add(self.promote(context));
        }
        let substituted_type = results.add_value(self.type_.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        ));
        let Some(type_) = substituted_type else {
            // Resolving against a type we failed to substitute would only produce
            // follow-up errors about types that were never meant to be compared.
            return results.into();
        };
        self.type_ = type_;

        let result = match &mut self.kind {
            ExpressionKind::Array(e) => e.resolve(context, &self.type_),
            ExpressionKind::Assign(e) => e.resolve(context, &self.type_),
            ExpressionKind::Block(e) => e.resolve(context, &self.type_),
            ExpressionKind::Break(e) => e.resolve(context, &self.type_),
            ExpressionKind::Call(e) => e.resolve(context, &self.type_),
            ExpressionKind::Cast(e) => e.resolve(context, &self.type_),
            // TODO: verify label
            ExpressionKind::Continue(_e) => Ok(()),
            ExpressionKind::FieldAccess(e) => e.resolve(context, &self.type_),
            ExpressionKind::ForLoop(e) => e.resolve(context, &self.type_),
            ExpressionKind::Group(e) => e.resolve(context, &self.type_),
            ExpressionKind::Loop(e) => e.resolve(context, &self.type_),
            ExpressionKind::If(e) => e.resolve(context, &self.type_),
            ExpressionKind::Literal(e) => e.resolve(context, &self.type_),
            ExpressionKind::Match(e) => e.resolve(context, &self.type_),
            ExpressionKind::FunctionPointer(e) => e.resolve(context, &self.type_),
            ExpressionKind::LocalBindingValue(e) => e.resolve(context, &self.type_),
            ExpressionKind::UnitStructOrVariantValue(e) => e.resolve(context, &self.type_),
            ExpressionKind::Const(e) => e.resolve(context, &self.type_),
            ExpressionKind::Parenthesized(e) => e.resolve(context, &self.type_),
            ExpressionKind::Range(e) => e.resolve(context, &self.type_),
            ExpressionKind::Reference(e) => e.resolve(context, &self.type_),
            ExpressionKind::Return(e) => e.resolve(context, &self.type_),
            ExpressionKind::StructOrVariant(e) => e.resolve(context, &self.type_),
            ExpressionKind::Tuple(e) => e.resolve(context, &self.type_),
            ExpressionKind::WhileLoop(e) => e.resolve(context, &self.type_),
            ExpressionKind::Binary(e) => e.resolve(context, &self.type_),
            ExpressionKind::Unary(e) => e.resolve(context, &self.type_),
            ExpressionKind::Index(e) => e.resolve(context, &self.type_),
            ExpressionKind::MethodCall(e) => e.resolve(context, &self.type_),
        };
        results.add(result);
        if context.strength < 2 {
            // TODO: return error?
            let _ = self.promote(context);
        }

        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct ArrayExpression {
    pub elements: Vec<Expression>,
    pub syn_repr: syn::ExprArray,
}

impl ArrayExpression {
    pub fn new(
        syn_repr: syn::ExprArray,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            elements: syn_repr
                .elems
                .iter()
                .map(|element| Expression::new(element.clone(), context))
                .collect::<Result<_>>()?,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        for item in &mut self.elements {
            results.add(item.resolve(context));
            results.add(context.equalize_types(
                &item.type_,
                &item.syn_repr.span(),
                self_type,
                Some(&self.syn_repr.span()),
            ));
        }
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct TupleExpression {
    pub fields: Vec<Expression>,
    pub syn_repr: syn::ExprTuple,
}

impl TupleExpression {
    pub fn new(
        syn_repr: syn::ExprTuple,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            fields: syn_repr
                .elems
                .iter()
                .map(|element| Expression::new(element.clone(), context))
                .collect::<Result<_>>()?,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        for field in &mut self.fields {
            results.add(field.resolve(context));
        }
        if let Type::Tuple(self_type) = self_type
            && self_type.fields().len() == self.fields.len()
        {
            for (item, self_type_item) in self.fields.iter().zip(self_type.fields()) {
                results.add(context.equalize_types(
                    &item.type_,
                    &item.syn_repr.span(),
                    self_type_item,
                    Some(&self.syn_repr.span()),
                ));
            }
        } else {
            let new_self_type = Type::Tuple(TupleType::new(
                self.fields.iter().map(|e| e.type_.clone()).collect(),
            ));
            results.add(context.equalize_types(
                self_type,
                &self.syn_repr.span(),
                &new_self_type,
                None,
            ));
        }
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct AssignExpression {
    pub left: Box<Expression>,
    pub right: Box<Expression>,
    pub syn_repr: syn::ExprAssign,
}

impl AssignExpression {
    pub fn new(
        syn_repr: syn::ExprAssign,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            left: Box::new(Expression::new((*syn_repr.left).clone(), context)?),
            right: Box::new(Expression::new((*syn_repr.right).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.left.resolve(context));
        results.add(self.right.resolve(context));
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::UNIT, None));
        results.add(context.equalize_types(
            &self.left.type_,
            &self.left.syn_repr.span(),
            &self.right.type_,
            Some(&self.right.syn_repr.span()),
        ));
        // TODO: verify that left is a valid place expression.
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct GroupExpression {
    pub inner: Box<Expression>,
    pub syn_repr: syn::ExprGroup,
}

impl GroupExpression {
    pub fn new(
        syn_repr: syn::ExprGroup,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            inner: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.inner.resolve(context));
        results.add(context.equalize_types(
            self_type,
            &self.syn_repr.span(),
            &self.inner.type_,
            None,
        ));
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct ParenthesizedExpression {
    pub inner: Box<Expression>,
    pub syn_repr: syn::ExprParen,
}

impl ParenthesizedExpression {
    pub fn new(
        syn_repr: syn::ExprParen,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            inner: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.inner.resolve(context));
        results.add(context.equalize_types(
            self_type,
            &self.syn_repr.span(),
            &self.inner.type_,
            None,
        ));
        results.into()
    }
}

// Temporary representation, should be replaced with `ResolvedCallExpression`.
#[derive(Debug, Clone)]
pub struct BinaryExpression {
    pub left: Box<Expression>,
    pub right: Box<Expression>,
    pub syn_repr: syn::ExprBinary,
}

impl BinaryExpression {
    pub fn new(
        syn_repr: syn::ExprBinary,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            left: Box::new(Expression::new((*syn_repr.left).clone(), context)?),
            right: Box::new(Expression::new((*syn_repr.right).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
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
                                impl_.trait_instance().arguments.first().is_some_and(|arg| {
                                    arg.as_numeric().is_some_and(|arg| arg.is_known_integer())
                                })
                            } else {
                                true
                            }
                        })
                        .collect_vec();
                    if impls.len() == 1 {
                        let arg_type =
                            results.add_value(impls[0].trait_instance().arguments.first().context(
                                context.error_level,
                                "missing generic arg in binary operator trait",
                            ));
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

    pub fn promote(
        &self,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Option<CallExpression>> {
        if matches!(self.syn_repr.op, BinOp::And(_) | BinOp::Or(_)) {
            return Ok(None);
        }

        let (trait_path, method_name, take_ref) =
            binary_op_to_trait(&self.syn_repr.op, context.error_level)?;

        let trait_instance = TraitInstance {
            trait_: context.interpreter.scopes.trait_item(trait_path)?.clone(),
            arguments: vec![self.right.type_.clone()],
        };
        let trait_impl = context
            .interpreter
            .scopes
            .all_trait_impls(&self.left.type_)
            .find(|impl_| impl_.trait_instance() == &trait_instance);
        let Some(trait_impl) = trait_impl else {
            bail!(Error::new(
                ErrorId::MissingOperatorTraitImplementation,
                &self.syn_repr.op,
                format!(
                    "trait `{}` is not implemented for {}",
                    trait_instance,
                    self.left.type_.description_for_error()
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
                self.syn_repr.op.span().clone().into_owned(),
            ))
            .with_context(context.error_level, || {
                format!(
                    "missing method {:?} in well known trait {:?}",
                    method_name, trait_path.ident
                )
            })?
            .clone();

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
}

// Temporary representation, should be replaced with `ResolvedCallExpression`.
#[derive(Debug, Clone)]
pub struct UnaryExpression {
    pub base: Box<Expression>,
    pub syn_repr: syn::ExprUnary,
}

impl UnaryExpression {
    pub fn new(
        syn_repr: syn::ExprUnary,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.base.resolve(context));
        //let (trait_path, _method_name) = unary_op_to_trait(&self.syn_repr.op)?;
        match &self.syn_repr.op {
            syn::UnOp::Deref(_) => {
                results.add(context.equalize_types(
                    &self.base.type_,
                    &self.base.syn_repr.span(),
                    &Type::RefMut {
                        target: Box::new(self_type.clone()),
                    },
                    Some(&self.syn_repr.span()),
                ));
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

    pub fn promote(
        &self,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Option<CallExpression>> {
        if matches!(self.syn_repr.op, UnOp::Deref(_)) {
            // TODO: we should promote derefs that use real `Deref` trait impl.
            return Ok(None);
        }

        let (trait_path, method_name) = unary_op_to_trait(&self.syn_repr.op, context.error_level)?;

        let trait_instance = TraitInstance {
            trait_: context.interpreter.scopes.trait_item(trait_path)?.clone(),
            arguments: Vec::new(),
        };
        let trait_impl = context
            .interpreter
            .scopes
            .all_trait_impls(&self.base.type_)
            .find(|impl_| impl_.trait_instance() == &trait_instance);
        let Some(trait_impl) = trait_impl else {
            bail!(Error::new(
                ErrorId::MissingOperatorTraitImplementation,
                &self.syn_repr.op,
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
                self.syn_repr.op.span().clone().into_owned(),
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
}

// Temporary representation, should be replaced with `ResolvedCallExpression`.
#[derive(Debug, Clone)]
pub struct IndexExpression {
    pub base: Box<Expression>,
    pub index: Box<Expression>,
    pub syn_repr: syn::ExprIndex,
}

impl IndexExpression {
    pub fn new(
        syn_repr: syn::ExprIndex,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            index: Box::new(Expression::new((*syn_repr.index).clone(), context)?),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        _self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.base.resolve(context));
        results.add(self.index.resolve(context));
        let trait_path = &WELL_KNOWN_TRAITS.index;
        let impls = results.add_value(context.interpreter.scopes.trait_impls(
            context.interpreter,
            &self.base.type_,
            TraitRequest::Path(trait_path),
            &self.syn_repr.span(),
            context.error_level,
        ));
        let impls = impls
            .into_iter()
            .flatten()
            .filter(|impl_| {
                if self
                    .index
                    .type_
                    .as_numeric()
                    .is_some_and(|n| n.is_unknown_integer())
                {
                    impl_.trait_instance().arguments.first().is_some_and(|arg| {
                        arg.as_numeric().is_some_and(|arg| arg.is_known_integer())
                    })
                } else {
                    true
                }
            })
            .collect_vec();
        if impls.len() == 1 {
            let arg_type = results.add_value(
                impls[0]
                    .trait_instance()
                    .arguments
                    .first()
                    .context(context.error_level, "missing generic arg in index trait"),
            );
            if let Some(arg_type) = arg_type {
                results.add(
                    context.equalize_types(
                        &self.index.type_,
                        &self.index.syn_repr.span(),
                        arg_type,
                        impls[0]
                            .syn_item()
                            .trait_
                            .as_ref()
                            .and_then(|t| t.1.segments.last())
                            .map(|s| s.span())
                            .as_deref(),
                    ),
                );
            }
        }
        results.into()
    }
}

// Potentially with a label.
#[derive(Debug, Clone)]
pub struct BlockExpression {
    // from syn_repr: label
    pub block: Block,
    pub syn_repr: SynExprBlock,
}

impl BlockExpression {
    pub fn new(
        syn_repr: impl Into<SynExprBlock>,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        let syn_repr = syn_repr.into();
        let mut new_context = context.enter_scope(ScopePathComponent::block(syn_repr.block()));
        let block = Block::new(syn_repr.block().clone(), &mut new_context)?;
        Ok(Self { block, syn_repr })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.block().span());
        let mut new_context = context.enter_scope(ScopePathComponent::block(self.syn_repr.block()));
        results.add(self.block.resolve(&mut new_context, None));
        drop(new_context);
        for (type_, span) in self.block.returned_types() {
            results.add(context.equalize_types(&type_, &span, self_type, None));
        }
        results.into()
    }
}

#[derive(Debug, Clone, From)]
pub enum SynExprBlock {
    Block(syn::ExprBlock),
    Const(syn::ExprConst),
    Unsafe(syn::ExprUnsafe),
}

impl SynExprBlock {
    pub fn block(&self) -> &syn::Block {
        match self {
            SynExprBlock::Block(expr) => &expr.block,
            SynExprBlock::Const(expr) => &expr.block,
            SynExprBlock::Unsafe(expr) => &expr.block,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BreakExpression {
    pub value: Option<Box<Expression>>,
    pub syn_repr: syn::ExprBreak,
}

impl BreakExpression {
    pub fn new(
        syn_repr: syn::ExprBreak,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            value: syn_repr
                .expr
                .as_ref()
                .map(|expr| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        if let Some(value) = &mut self.value {
            results.add(value.resolve(context));
        }
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::Never, None));
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct ReturnExpression {
    pub value: Option<Box<Expression>>,
    pub syn_repr: syn::ExprReturn,
}

impl ReturnExpression {
    pub fn new(
        syn_repr: syn::ExprReturn,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            value: syn_repr
                .expr
                .as_ref()
                .map(|expr| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        if let Some(value) = &mut self.value {
            results.add(value.resolve(context));
        }
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::Never, None));
        results.into()
    }
}

#[derive(Debug, Clone, From)]
pub enum SynExprCall {
    Call(syn::ExprCall),
    MethodCall(syn::ExprMethodCall),
    Binary(syn::ExprBinary),
    Unary(syn::ExprUnary),
    Index(syn::ExprIndex),
}

impl From<SynExprCall> for syn::Expr {
    fn from(value: SynExprCall) -> Self {
        match value {
            SynExprCall::Call(expr) => syn::Expr::Call(expr),
            SynExprCall::MethodCall(expr) => syn::Expr::MethodCall(expr),
            SynExprCall::Binary(expr) => syn::Expr::Binary(expr),
            SynExprCall::Unary(expr) => syn::Expr::Unary(expr),
            SynExprCall::Index(expr) => syn::Expr::Index(expr),
        }
    }
}

impl SynExprCall {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynExprCall::Call(expr) => expr.span(),
            SynExprCall::MethodCall(expr) => expr.span(),
            SynExprCall::Binary(expr) => expr.span(),
            SynExprCall::Unary(expr) => expr.span(),
            SynExprCall::Index(expr) => expr.span(),
        }
    }

    /// Returns `true` if the syn expr call is [`MethodCall`].
    ///
    /// [`MethodCall`]: SynExprCall::MethodCall
    #[must_use]
    pub fn is_method_call(&self) -> bool {
        matches!(self, Self::MethodCall(..))
    }
}

#[derive(Debug, Clone)]
pub struct CallExpression {
    pub callable: Box<Expression>,
    pub arguments: Vec<Expression>,
    pub syn_repr: SynExprCall,
}

impl CallExpression {
    pub fn from_call(
        syn_repr: syn::ExprCall,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            callable: Box::new(Expression::new((*syn_repr.func).clone(), context)?),
            arguments: syn_repr
                .args
                .iter()
                .map(|element| Expression::new(element.clone(), context))
                .collect::<Result<_>>()?,
            syn_repr: syn_repr.into(),
        })
    }

    pub fn from_method(
        method: &MethodDefinition,
        arguments: Vec<Expression>,
        syn_repr: impl Into<SynExprCall>,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        let syn_repr = syn_repr.into();
        let operation_span = match &syn_repr {
            SynExprCall::Call(expr) => expr.func.span(),
            SynExprCall::MethodCall(expr) => Cow::Borrowed(expr.method.span()),
            SynExprCall::Binary(expr) => expr.op.span(),
            SynExprCall::Unary(expr) => expr.op.span(),
            SynExprCall::Index(expr) => Cow::Owned(expr.bracket_token.span.open()),
        };
        let callable_syn_expr = match &syn_repr {
            SynExprCall::Call(expr) => (*expr.func).clone(),
            SynExprCall::MethodCall(expr) => syn::Expr::MethodCall(expr.clone()),
            SynExprCall::Binary(expr) => syn::Expr::Binary(expr.clone()),
            SynExprCall::Unary(expr) => syn::Expr::Unary(expr.clone()),
            SynExprCall::Index(expr) => syn::Expr::Index(expr.clone()),
        };
        let operation_repr = match &syn_repr {
            SynExprCall::Call(_) => bail!(
                context.error_level,
                "SynExprCall::Call in CallExpression::from_method"
            ),
            SynExprCall::MethodCall(expr) => SynExprFunctionPointer::MethodCall(expr.clone()),
            SynExprCall::Binary(expr) => SynExprFunctionPointer::Binary(expr.clone()),
            SynExprCall::Unary(expr) => SynExprFunctionPointer::Unary(expr.clone()),
            SynExprCall::Index(expr) => SynExprFunctionPointer::Index(expr.clone()),
        };

        let mut mapping = context.insert_unknowns_mapping(method.as_function().generics());
        if let Some(generics) = method.as_function().impl_or_trait_generics() {
            mapping.extend(context.insert_unknowns_mapping(generics));
        }
        let method = method.substitute_params(
            context.interpreter,
            &operation_span,
            &mapping,
            context.error_level,
        )?;

        let callable = FunctionPointerExpression {
            kind: FunctionPointerExpressionKind::Function(method.as_function().clone()),
            syn_repr: operation_repr,
        };

        Ok(CallExpression {
            callable: Box::new(Expression {
                kind: callable.into(),
                type_: method.as_function().fn_type().clone().into(),
                syn_repr: callable_syn_expr,
            }),
            arguments,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.callable.resolve(context));
        for argument in &mut self.arguments {
            results.add(argument.resolve(context));
        }
        if let Type::Fn(fn_type) = &self.callable.type_ {
            if fn_type.arguments().len() != self.arguments.len() {
                let argument_count_adjustment = if self.syn_repr.is_method_call() { 1 } else { 0 };
                results.add(Err(Error::new(
                    ErrorId::InvalidNumberOfArguments,
                    &self.syn_repr.span(),
                    format!(
                        "invalid number of arguments: expected {}, provided {}",
                        fn_type
                            .arguments()
                            .len()
                            .saturating_sub(argument_count_adjustment),
                        self.arguments
                            .len()
                            .saturating_sub(argument_count_adjustment)
                    ),
                    "invalid number of arguments",
                    context.error_level,
                )));
            } else {
                // Pairing arguments up is only meaningful when the counts agree.
                for (provided, expected) in self.arguments.iter().zip(fn_type.arguments()) {
                    results.add(context.equalize_types(
                        &provided.type_,
                        &provided.syn_repr.span(),
                        expected,
                        None,
                    ));
                }
            }
            results.add(context.equalize_types(
                self_type,
                &self.syn_repr.span(),
                fn_type.return_type(),
                // TODO: fetch fn return type declaration span
                None,
            ));
        } else {
            let expected_fn_type = FnType::new(
                self.arguments.iter().map(|arg| arg.type_.clone()).collect(),
                self_type.clone(),
            );
            results.add(context.equalize_types(
                &self.callable.type_,
                &self.callable.syn_repr.span(),
                &Type::Fn(Box::new(expected_fn_type)),
                None,
            ));
        }
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct CastExpression {
    pub inner: Box<Expression>,
    pub destination_type: Type,
    pub syn_repr: syn::ExprCast,
}

impl CastExpression {
    pub fn new(syn_repr: syn::ExprCast, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            inner: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            destination_type: context.parse_type(&syn_repr.ty)?,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let destination_type = results.add_value(self.destination_type.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        ));

        results.add(self.inner.resolve(context));
        if let Some(destination_type) = destination_type {
            self.destination_type = destination_type;
            results.add(context.equalize_types(
                self_type,
                &self.syn_repr.span(),
                &self.destination_type,
                Some(&self.syn_repr.ty.span()),
            ));
        }
        results.into()
    }
}

#[derive(Debug, Clone)]
pub enum FieldAccessKind {
    Struct(StructDefinition),
    Tuple(TupleType),
}

#[derive(Debug, Clone)]
pub struct FieldAccessExpression {
    // from syn_repr: member
    pub kind: Option<FieldAccessKind>,
    pub base: Box<Expression>,
    pub syn_repr: syn::ExprField,
}

impl FieldAccessExpression {
    pub fn new(
        syn_repr: syn::ExprField,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new((*syn_repr.base).clone(), context)?),
            kind: None,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.base.resolve(context));
        let field_type = match self.base.type_() {
            Type::Struct(type_) => {
                let definition = results.add_value(type_.struct_definition(
                    context.interpreter,
                    &self.syn_repr.base.span(),
                    context.error_level,
                ));
                let Some(definition) = definition else {
                    return results.into();
                };
                self.kind = Some(FieldAccessKind::Struct(definition.clone()));
                match definition.fields() {
                    FieldsDefinitionKind::Named(fields) => match &self.syn_repr.member {
                        syn::Member::Named(ident) => {
                            fields.get(ident).map(|field| field.type_().clone())
                        }
                        syn::Member::Unnamed(_) => None,
                    },
                    FieldsDefinitionKind::Unnamed(fields) => match &self.syn_repr.member {
                        syn::Member::Named(_) => None,
                        syn::Member::Unnamed(index) => index
                            .index
                            .try_into_type::<usize>()
                            .ok()
                            .and_then(|index| fields.get(index))
                            .map(|field| field.type_().clone()),
                    },
                    FieldsDefinitionKind::Unit => None,
                }
            }
            Type::Tuple(type_) => {
                self.kind = Some(FieldAccessKind::Tuple(type_.clone()));
                match &self.syn_repr.member {
                    syn::Member::Named(_) => None,
                    syn::Member::Unnamed(index) => index
                        .index
                        .try_into_type::<usize>()
                        .ok()
                        .and_then(|index| type_.fields().get(index).cloned()),
                }
            }
            Type::Unknown(_) => return results.into(),
            _ => {
                results.add(Err(Error::new(
                    ErrorId::ExpectedStruct,
                    &self.syn_repr.base,
                    format!("{} doesn't have fields", self.base.type_()),
                    "invalid field access",
                    context.error_level,
                )));
                return results.into();
            }
        };

        let Some(field_type) = field_type else {
            results.add(Err(Error::new(
                ErrorId::UnresolvedName,
                &self.syn_repr.base,
                format!(
                    "no field `{}` on {}",
                    member_text(&self.syn_repr.member),
                    self.base.type_().description_for_error(),
                ),
                "unknown field",
                context.error_level,
            )));
            return results.into();
        };

        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &field_type, None));
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct ForLoopExpression {
    pub pattern: Pattern,
    pub iterator: Box<Expression>,
    pub body: Block,
    pub syn_repr: syn::ExprForLoop,
}

impl ForLoopExpression {
    pub fn new(
        syn_repr: syn::ExprForLoop,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        let iterator = Box::new(Expression::new((*syn_repr.expr).clone(), context)?);
        let mut new_context = context.enter_scope(ScopePathComponent::for_loop(&syn_repr));
        let pattern = Pattern::new((*syn_repr.pat).clone(), &mut new_context)?;
        let body = Block::new(syn_repr.body.clone(), &mut new_context)?;
        Ok(Self {
            pattern,
            iterator,
            body,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.iterator.resolve(context));
        let mut new_context = context.enter_scope(ScopePathComponent::block(&self.syn_repr.body));
        results.add(self.pattern.resolve(&mut new_context));
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        // TODO: forbid breaks with value inside for loop
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::UNIT, None));
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct LoopExpression {
    pub body: Block,
    pub syn_repr: syn::ExprLoop,
}

impl LoopExpression {
    pub fn new(syn_repr: syn::ExprLoop, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        let mut new_context = context.enter_scope(ScopePathComponent::block(&syn_repr.body));
        let body = Block::new(syn_repr.body.clone(), &mut new_context)?;
        Ok(Self { body, syn_repr })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        _self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let mut new_context = context.enter_scope(ScopePathComponent::block(&self.syn_repr.body));
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        let (last_expr_type, last_expr_span) = self.body.last_expr_type();
        results.add(context.equalize_types(&last_expr_type, &last_expr_span, &Type::UNIT, None));
        // TODO: look for matching breaks inside body and equalize break value types.
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct WhileLoopExpression {
    pub condition: Box<Expression>,
    pub body: Block,
    pub syn_repr: syn::ExprWhile,
}

impl WhileLoopExpression {
    pub fn new(
        syn_repr: syn::ExprWhile,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        let mut new_context = context.enter_scope(ScopePathComponent::while_(&syn_repr));
        let condition = Box::new(Expression::new((*syn_repr.cond).clone(), &mut new_context)?);
        let body = Block::new(syn_repr.body.clone(), &mut new_context)?;
        Ok(Self {
            condition,
            body,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        _self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let mut new_context = context.enter_scope(ScopePathComponent::while_(&self.syn_repr));
        results.add(self.condition.resolve(&mut new_context));
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        results.add(context.equalize_types(
            &self.condition.type_,
            &self.condition.syn_repr.span(),
            &Type::BOOL,
            None,
        ));
        let (last_expr_type, last_expr_span) = self.body.last_expr_type();
        results.add(context.equalize_types(&last_expr_type, &last_expr_span, &Type::UNIT, None));
        // TODO: forbid breaks with value inside while loop
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct IfExpression {
    pub condition: Box<Expression>,
    pub then: Block,
    pub else_: Option<Box<Expression>>,
    pub syn_repr: syn::ExprIf,
}

impl IfExpression {
    pub fn new(syn_repr: syn::ExprIf, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        let mut new_context = context.enter_scope(ScopePathComponent::if_then(&syn_repr));
        let condition = Box::new(Expression::new((*syn_repr.cond).clone(), &mut new_context)?);
        let then = Block::new(syn_repr.then_branch.clone(), &mut new_context)?;
        drop(new_context);
        Ok(Self {
            condition,
            then,
            else_: syn_repr
                .else_branch
                .as_ref()
                .map(|(_, expr)| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let mut new_context = context.enter_scope(ScopePathComponent::if_then(&self.syn_repr));
        results.add(self.condition.resolve(&mut new_context));
        results.add(self.then.resolve(&mut new_context, None));
        drop(new_context);
        if let Some(else_) = &mut self.else_ {
            results.add(else_.resolve(context));
        }
        if context.strength >= 1 {
            results.add(context.equalize_types(
                &self.condition.type_,
                &self.condition.syn_repr.span(),
                &Type::BOOL,
                None,
            ));
        }
        let (then_last_expr_type, then_last_expr_span) = self.then.last_expr_type();

        if let Some(else_) = &self.else_ {
            results.add(context.equalize_types(
                &then_last_expr_type,
                &then_last_expr_span,
                self_type,
                Some(&self.syn_repr.span()),
            ));
            results.add(context.equalize_types(
                &then_last_expr_type,
                &then_last_expr_span,
                &else_.type_,
                Some(&else_.syn_repr.span()),
            ));
        } else {
            results.add(context.equalize_types(
                &then_last_expr_type,
                &then_last_expr_span,
                &Type::UNIT,
                None,
            ));
        }
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct LiteralExpression {
    pub literal: Literal,
    pub syn_repr: syn::ExprLit,
}

impl LiteralExpression {
    pub fn new(syn_repr: syn::ExprLit, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            literal: Literal::new(syn_repr.lit.clone(), context)?,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        if let Some(new_type) = results.add_value(self.literal.type_.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        )) {
            self.literal.type_ = new_type;
        }
        if context.strength == 3 {
            if let Type::Numeric(numeric) = &self.literal.type_ {
                if numeric.is_unknown_integer() {
                    results.add(context.equalize_types(
                        &self.literal.type_,
                        self.literal.syn_repr.span(),
                        &Type::Numeric(NumericType::Integer(IntegerType::I32)),
                        None,
                    ));
                } else if numeric.is_unknown_float() {
                    results.add(context.equalize_types(
                        &self.literal.type_,
                        self.literal.syn_repr.span(),
                        &Type::Numeric(NumericType::Float(FloatType::F64)),
                        None,
                    ));
                }
            }
        }
        // TODO: validate type after substitution
        results.add(context.equalize_types(
            &self.literal.type_,
            self.literal.syn_repr.span(),
            self_type,
            None,
        ));
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Box<Expression>>,
    pub body: Box<Expression>,
    pub syn_repr: syn::Arm,
}

impl MatchArm {
    pub fn new(syn_repr: syn::Arm, context: &mut FunctionAnalysisContext<'_>) -> Result<Self> {
        let mut new_context = context.enter_scope(ScopePathComponent::match_arm(&syn_repr));

        let pattern = Pattern::new(syn_repr.pat.clone(), &mut new_context)?;
        let guard = syn_repr
            .guard
            .as_ref()
            .map(|(_, expr)| Expression::new((**expr).clone(), &mut new_context))
            .transpose()?
            .map(Box::new);
        let body = Box::new(Expression::new((*syn_repr.body).clone(), &mut new_context)?);
        Ok(Self {
            pattern,
            guard,
            body,
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut FunctionAnalysisContext<'_>) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let mut new_context = context.enter_scope(ScopePathComponent::match_arm(&self.syn_repr));
        results.add(self.pattern.resolve(&mut new_context));
        if let Some(guard) = &mut self.guard {
            results.add(guard.resolve(&mut new_context));
        }
        results.add(self.body.resolve(&mut new_context));
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct MatchExpression {
    pub base: Box<Expression>,
    pub arms: Vec<MatchArm>,
    pub syn_repr: syn::ExprMatch,
}

impl MatchExpression {
    pub fn new(
        syn_repr: syn::ExprMatch,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            arms: syn_repr
                .arms
                .iter()
                .map(|element| MatchArm::new(element.clone(), context))
                .collect::<Result<_>>()?,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.base.resolve(context));
        for arm in &mut self.arms {
            results.add(arm.resolve(context));
            results.add(context.equalize_types(
                &arm.body.type_,
                &arm.body.syn_repr.span(),
                self_type,
                Some(&self.syn_repr.span()),
            ));
        }
        results.into()
    }
}

// Temporary representation, should be replaced with `ResolvedCallExpression`.
#[derive(Debug, Clone)]
pub struct MethodCallExpression {
    pub receiver: Box<Expression>,
    pub generic_arguments: Vec<Type>,
    pub arguments: Vec<Expression>,
    pub syn_repr: syn::ExprMethodCall,
}

impl MethodCallExpression {
    pub fn new(
        syn_repr: syn::ExprMethodCall,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        let mut generic_arguments = Vec::new();
        if let Some(turbofish) = &syn_repr.turbofish {
            for arg in &turbofish.args {
                #[expect(clippy::single_match)]
                match arg {
                    syn::GenericArgument::Type(type_) => {
                        generic_arguments.push(context.parse_type(type_)?);
                    }
                    // TODO: support other options
                    _ => {}
                }
            }
        }
        Ok(Self {
            receiver: Box::new(Expression::new((*syn_repr.receiver).clone(), context)?),
            generic_arguments,
            arguments: syn_repr
                .args
                .iter()
                .map(|element| Expression::new(element.clone(), context))
                .collect::<Result<_>>()?,
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        _self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        for type_ in &mut self.generic_arguments {
            let substituted = results.add_value(type_.substitute_params(
                context.interpreter,
                &self.syn_repr.span(),
                context.current_type_substitutions,
                context.error_level,
            ));
            if let Some(substituted) = substituted {
                *type_ = substituted;
            }
        }
        results.add(self.receiver.resolve(context));
        for argument in &mut self.arguments {
            results.add(argument.resolve(context));
        }
        results.into()
    }

    pub fn promote(&self, context: &mut FunctionAnalysisContext<'_>) -> Result<CallExpression> {
        let method = find_matching_method(
            context.interpreter,
            &context.scope_path,
            &self.receiver.type_,
            &self.syn_repr.method,
            context.error_level,
        )?;

        let method_receiver_type = method
            .receiver_type()
            .context(context.error_level, "missing receiver type")?;
        let receiver_expr = match method_receiver_type {
            _ if method_receiver_type == &self.receiver.type_ => (*self.receiver).clone(),
            Type::Ref { target } | Type::RefMut { target } if **target == self.receiver.type_ => {
                Expression::new_reference(
                    (*self.receiver).clone(),
                    method_receiver_type.is_ref_mut(),
                )
            }
            _ => bail!(unsupported(
                &self.receiver.syn_repr,
                format!(
                    "receiver type: declared `{}`, actual `{}`",
                    method_receiver_type, &self.receiver.type_
                ),
                context.error_level
            )),
        };

        CallExpression::from_method(
            &method,
            once(receiver_expr)
                .chain(self.arguments.iter().cloned())
                .collect(),
            self.syn_repr.clone(),
            context,
        )
    }
}

pub enum SynMethodCall {
    MethodCall(syn::ExprMethodCall),
    Binary(syn::ExprBinary),
    Unary(syn::ExprUnary),
    Index(syn::ExprIndex),
}

#[derive(Debug, Clone, From)]
pub enum FunctionPointerExpressionKind {
    // Functions, methods (both inherent and trait impls),
    // tuple struct/variant constructors
    Function(FunctionDefinition),
    // Trait impl method on a type that is not yet substituted.
    ParameterDependent(ParameterDependentMethod),
}

#[derive(Debug, Clone)]
pub struct LocalBindingValueExpression {
    pub binding_ident: LocalBindingIdent,
    pub syn_repr: syn::ExprPath,
}

impl LocalBindingValueExpression {
    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let type_ = context.local_type(&self.binding_ident)?;
        context.equalize_types(&type_, &self.syn_repr.span(), self_type, None)
    }
}

#[derive(Debug, Clone, From)]
pub enum SynExprFunctionPointer {
    Path(syn::ExprPath),
    MethodCall(syn::ExprMethodCall),
    Binary(syn::ExprBinary),
    Unary(syn::ExprUnary),
    Index(syn::ExprIndex),
}

impl SynExprFunctionPointer {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynExprFunctionPointer::Path(expr) => expr.span(),
            SynExprFunctionPointer::MethodCall(expr) => expr.span(),
            SynExprFunctionPointer::Binary(expr) => expr.span(),
            SynExprFunctionPointer::Unary(expr) => expr.span(),
            SynExprFunctionPointer::Index(expr) => expr.span(),
        }
    }

    pub fn as_method_call(&self) -> Option<&syn::ExprMethodCall> {
        if let Self::MethodCall(v) = self {
            Some(v)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
pub struct FunctionPointerExpression {
    pub kind: FunctionPointerExpressionKind,
    pub syn_repr: SynExprFunctionPointer,
}

impl FunctionPointerExpression {
    pub fn new(
        kind: impl Into<FunctionPointerExpressionKind>,
        syn_repr: impl Into<SynExprFunctionPointer>,
    ) -> Self {
        Self {
            kind: kind.into(),
            syn_repr: syn_repr.into(),
        }
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        match &mut self.kind {
            FunctionPointerExpressionKind::Function(definition) => {
                *definition = definition
                    .substitute_params(
                        context.interpreter,
                        &self.syn_repr.span(),
                        context.current_type_substitutions,
                        context.error_level,
                    )
                    .map_err(|err| {
                        if let Some(syn_method) = self.syn_repr.as_method_call() {
                            let Some(first_arg) = definition.fn_type().arguments().first() else {
                                return Error::new_spanless(
                                    ErrorId::Internal,
                                    "missing first argument for method",
                                    crate::ErrorLevel::Detailed,
                                );
                            };
                            Error::new(
                                ErrorId::MethodTraitBoundNotSatisfied,
                                &syn_method.method,
                                format!(
                                    "the method `{}` exists for {}, \
                                    but its trait bounds were not satisfied",
                                    &syn_method.method,
                                    first_arg.description_for_error(),
                                ),
                                "method cannot be called due to unsatisfied trait bounds",
                                context.error_level,
                            )
                            .with_details(err.details())
                        } else {
                            err
                        }
                    })?;
            }
            FunctionPointerExpressionKind::ParameterDependent(method) => {
                // TODO: verify bounds
                *method = method.substitute_params(
                    context.interpreter,
                    &self.syn_repr.span(),
                    context.current_type_substitutions,
                    context.error_level,
                )?;
            }
        };
        let fn_type = match &self.kind {
            FunctionPointerExpressionKind::Function(definition) => definition.fn_type(),
            FunctionPointerExpressionKind::ParameterDependent(_method) => {
                bail!(unsupported(
                    &self.syn_repr.span(),
                    "ParameterDependentMethod type",
                    context.error_level
                ));
            }
        };
        context.equalize_types(
            &Type::Fn(Box::new(fn_type.clone())),
            &self.syn_repr.span(),
            self_type,
            None,
        )
    }
}

#[derive(Debug, Clone)]
pub struct UnitStructOrVariantValueExpression {
    pub definition: StructOrVariantDefinition,
    pub syn_repr: syn::ExprPath,
}

impl UnitStructOrVariantValueExpression {
    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        self.definition = self.definition.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        )?;

        context.equalize_types(
            self_type,
            &self.syn_repr.span(),
            &self.definition.as_type(),
            None,
        )
    }
}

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

#[derive(Debug, Clone)]
pub struct RangeExpression {
    pub start: Option<Box<Expression>>,
    // from syn_repr: limits
    pub end: Option<Box<Expression>>,
    pub syn_repr: syn::ExprRange,
}

impl RangeExpression {
    pub fn new(
        syn_repr: syn::ExprRange,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            start: syn_repr
                .start
                .as_ref()
                .map(|expr| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            end: syn_repr
                .end
                .as_ref()
                .map(|expr| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        _self_type: &Type,
    ) -> Result<()> {
        bail!(unsupported(
            &self.syn_repr,
            "range expression",
            context.error_level
        ));
    }
}

#[derive(Debug, Clone)]
pub struct ReferenceExpression {
    // from syn_repr: mutability
    pub base: Box<Expression>,
    pub syn_repr: SynReference,
}

#[derive(Debug, Clone, From)]
pub enum SynReference {
    Reference(syn::ExprReference),
    MethodReceiver {
        receiver_expression: syn::Expr,
        is_mutable: bool,
    },
}

impl SynReference {
    pub fn is_mutable(&self) -> bool {
        match self {
            SynReference::Reference(expr) => expr.mutability.is_some(),
            SynReference::MethodReceiver { is_mutable, .. } => *is_mutable,
        }
    }

    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynReference::Reference(expr) => expr.span(),
            SynReference::MethodReceiver {
                receiver_expression,
                ..
            } => receiver_expression.span(),
        }
    }
}

impl ReferenceExpression {
    pub fn new(
        syn_repr: syn::ExprReference,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new((*syn_repr.expr).clone(), context)?),
            syn_repr: syn_repr.into(),
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        results.add(self.base.resolve(context));
        let target = Box::new(self.base.type_.clone());
        let type_ = if self.syn_repr.is_mutable() {
            Type::RefMut { target }
        } else {
            Type::Ref { target }
        };
        results.add(context.equalize_types(&type_, &self.syn_repr.span(), self_type, None));
        results.into()
    }
}

#[derive(Debug, Clone)]
pub struct FieldValue {
    pub value: Box<Expression>,
    pub syn_repr: syn::FieldValue,
}

impl FieldValue {
    pub fn new(
        syn_repr: syn::FieldValue,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            value: Box::new(Expression::new(syn_repr.expr.clone(), context)?),
            syn_repr,
        })
    }
}

#[derive(Debug, Clone)]
pub struct StructOrVariantExpression {
    pub definition: StructOrVariantDefinition,
    pub fields: Vec<FieldValue>,
    pub rest: Option<Box<Expression>>,
    pub syn_repr: syn::ExprStruct,
}

impl StructOrVariantExpression {
    pub fn new(
        syn_repr: syn::ExprStruct,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> Result<Self> {
        let resolved = resolve_path_as_struct_variant_or_union(
            context.interpreter,
            context.binding_frames,
            &context.scope_path,
            syn_repr.qself.as_ref(),
            &syn_repr.path,
            PathContext::Declaration,
            context.error_level,
        )?;

        // TODO: make this conversion in name resolver
        let definition: StructOrVariantDefinition = match resolved {
            crate::name_resolver::StructVariantOrUnion::Struct(type_) => type_
                .struct_definition(
                    context.interpreter,
                    &syn_repr.path.span(),
                    context.error_level,
                )?
                .into(),
            crate::name_resolver::StructVariantOrUnion::EnumVariant(item) => item
                .type_
                .enum_definition(
                    context.interpreter,
                    &syn_repr.path.span(),
                    context.error_level,
                )?
                .variant(item.item.ident())?
                .into(),
        };

        let mapping = context.insert_unknowns_mapping(definition.type_params());
        let definition = definition.substitute_params(
            context.interpreter,
            &syn_repr.span(),
            &mapping,
            context.error_level,
        )?;

        Ok(Self {
            definition,
            fields: syn_repr
                .fields
                .iter()
                .map(|element| FieldValue::new(element.clone(), context))
                .collect::<Result<_>>()?,
            rest: syn_repr
                .rest
                .as_ref()
                .map(|expr| Expression::new((**expr).clone(), context))
                .transpose()?
                .map(Box::new),
            syn_repr,
        })
    }

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        let definition = results.add_value(self.definition.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        ));

        for field in &mut self.fields {
            results.add(field.value.resolve(context));
        }
        if let Some(rest) = &mut self.rest {
            results.add(rest.resolve(context));
        }
        if let Some(definition) = definition {
            self.definition = definition;
            results.add(context.equalize_types(
                &self.definition.as_type(),
                &self.syn_repr.span(),
                self_type,
                None,
            ));
        }
        results.into()
    }
}

pub fn parse_path_expression(
    syn_repr: syn::ExprPath,
    context: &mut FunctionAnalysisContext<'_>,
) -> Result<ExpressionKind> {
    let resolved = resolve_path_as_value_definition(
        context.interpreter,
        context.binding_frames,
        &context.scope_path,
        syn_repr.qself.as_ref(),
        &syn_repr.path,
        true,
        context.error_level,
    )?;
    let kind: ExpressionKind = match resolved {
        ValueDefinition::Local(ident) => LocalBindingValueExpression {
            binding_ident: ident,
            syn_repr,
        }
        .into(),
        ValueDefinition::Function(definition) => {
            let mut mapping = context.insert_unknowns_mapping(definition.generics());
            if let Some(generics) = definition.impl_or_trait_generics() {
                mapping.extend(context.insert_unknowns_mapping(generics));
            }
            let definition = definition.substitute_params(
                context.interpreter,
                &syn_repr.span(),
                &mapping,
                context.error_level,
            )?;
            FunctionPointerExpression::new(definition, syn_repr).into()
        }
        ValueDefinition::Struct(definition) => {
            let mapping = context.insert_unknowns_mapping(definition.type_params());
            let definition = definition.substitute_params(
                context.interpreter,
                &syn_repr.span(),
                &mapping,
                context.error_level,
            )?;

            match definition.fields() {
                FieldsDefinitionKind::Named(_) => bail!(Error::new(
                    ErrorId::ExpectedValue,
                    &syn_repr.span(),
                    format!(
                        "expected value, provided {}",
                        definition.description_for_error()
                    ),
                    "not a value",
                    context.error_level
                )),
                FieldsDefinitionKind::Unnamed(_) => {
                    let definition = definition
                        .as_function()
                        .context(context.error_level, "expected function")?;
                    FunctionPointerExpression::new(definition, syn_repr).into()
                }
                FieldsDefinitionKind::Unit => UnitStructOrVariantValueExpression {
                    definition: definition.into(),
                    syn_repr,
                }
                .into(),
            }
        }
        ValueDefinition::Variant(definition) => {
            let mapping = context.insert_unknowns_mapping(definition.enum_().type_params());
            let definition = definition.substitute_params(
                context.interpreter,
                &syn_repr.span(),
                &mapping,
                context.error_level,
            )?;

            match definition.fields() {
                FieldsDefinitionKind::Named(_) => bail!(
                    context.error_level,
                    "expected tuple variant or unit variant"
                ),
                FieldsDefinitionKind::Unnamed(_) => {
                    let definition = definition
                        .as_function()
                        .context(context.error_level, "expected function")?;
                    FunctionPointerExpression::new(definition, syn_repr).into()
                }
                FieldsDefinitionKind::Unit => UnitStructOrVariantValueExpression {
                    definition: definition.into(),
                    syn_repr,
                }
                .into(),
            }
        }
        ValueDefinition::Const(mut definition) => {
            if let Some(params) = definition.impl_or_trait_params() {
                let mapping = context.insert_unknowns_mapping(params);
                definition = definition.substitute_params(
                    context.interpreter,
                    &syn_repr.span(),
                    &mapping,
                    context.error_level,
                )?;
            }

            ConstExpression::new(definition, syn_repr).into()
        }
    };
    Ok(kind)
}
