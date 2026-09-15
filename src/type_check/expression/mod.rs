mod array;
mod assign;
mod binary;
mod block;
mod break_;
mod call;
mod cast;
mod const_;
mod const_parameter;
mod deref;
mod field_access;
mod for_loop;
mod function_pointer;
mod group;
mod if_;
mod index;
mod literal;
mod local_binding_value;
mod loop_;
mod lower;
mod macro_;
mod match_;
mod method_call;
mod parenthesized;
mod path;
mod range;
mod reference;
mod repeat;
mod return_;
mod struct_or_variant;
mod tuple;
mod unary;
mod unit_struct_or_variant_value;
mod unsize;
mod while_loop;

pub use self::{
    deref::{coerce_deref, coerce_pointer},
    macro_::MacroKind,
};

// Every expression kind is named here to build `ExpressionKind`; the kinds themselves
// stay inside this module.
use {
    self::{
        array::ArrayExpression,
        assign::AssignExpression,
        binary::BinaryExpression,
        block::BlockExpression,
        break_::BreakExpression,
        call::CallExpression,
        cast::CastExpression,
        const_::ConstExpression,
        field_access::FieldAccessExpression,
        for_loop::ForLoopExpression,
        function_pointer::{FunctionPointerExpression, SynExprFunctionPointer},
        group::GroupExpression,
        if_::IfExpression,
        index::IndexExpression,
        literal::LiteralExpression,
        local_binding_value::LocalBindingValueExpression,
        loop_::LoopExpression,
        macro_::MacroExpression,
        match_::MatchExpression,
        method_call::MethodCallExpression,
        parenthesized::ParenthesizedExpression,
        path::parse_path_expression,
        range::RangeExpression,
        reference::{ReferenceExpression, SynReference},
        repeat::RepeatExpression,
        return_::ReturnExpression,
        struct_or_variant::StructOrVariantExpression,
        tuple::TupleExpression,
        unary::UnaryExpression,
        unit_struct_or_variant_value::UnitStructOrVariantValueExpression,
        unsize::UnsizeExpression,
        while_loop::WhileLoopExpression,
    },
    crate::{
        bail,
        definitions::ParamMapping,
        error::{Error, ErrorId, ErrorLevel, Result, ResultCollector, WithErrSpan, unsupported},
        packages::Definitions,
        type_::{RefType, Type},
        type_check::{
            context::AnalysisContext, expression::const_parameter::ConstParameterExpression,
        },
    },
    derive_more::From,
    serde::{Deserialize, Serialize},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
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
    Macro(MacroExpression),
    Match(MatchExpression),
    FunctionPointer(FunctionPointerExpression),
    LocalBindingValue(LocalBindingValueExpression),
    UnitStructOrVariantValue(UnitStructOrVariantValueExpression),
    Const(ConstExpression),
    ConstParameter(ConstParameterExpression),
    Range(RangeExpression),
    Repeat(RepeatExpression),
    Reference(ReferenceExpression),
    Return(ReturnExpression),
    StructOrVariant(StructOrVariantExpression),
    Tuple(TupleExpression),
    WhileLoop(WhileLoopExpression),
    // `BinaryExpression`, `UnaryExpression`, `IndexExpression`, `MethodCallExpression`
    // should be promoted to `CallExpression` + `FunctionPointerExpression` (as `callable` field).
    Binary(BinaryExpression),
    Unary(UnaryExpression),
    Unsize(UnsizeExpression),
    Index(IndexExpression),
    MethodCall(MethodCallExpression),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Expression {
    pub kind: ExpressionKind,
    pub type_: Type,
    pub syn_repr: syn::Expr,
}

impl Expression {
    pub fn new(syn_repr: syn::Expr, context: &mut AnalysisContext<'_>) -> Result<Self> {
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
                syn::Expr::Infer(_) => {
                    // It can only appear in a const generic value, and we process that through
                    // `evaluate_const_param_expr`, not through type check representation (at least for now).
                    bail!(
                        context.error_level,
                        "Expr::Infer outside const generic param"
                    )
                }
                syn::Expr::Let(expr) => bail!(Error::new(
                    ErrorId::Internal,
                    expr,
                    "unexpected let expression",
                    "not valid here",
                    context.error_level,
                )),
                syn::Expr::Lit(expr) => LiteralExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Loop(expr) => LoopExpression::new(expr.clone(), context)?.into(),
                syn::Expr::Macro(expr) => MacroExpression::new(expr.mac.clone(), context)?.into(),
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
                syn::Expr::Repeat(expr) => RepeatExpression::new(expr.clone(), context)?.into(),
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
            type_: RefType::new(target.type_.clone(), is_mutable).into(),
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

    /// Mark this expression as a place that will be written through, so that any `*`
    /// inside it dispatches to `DerefMut` rather than `Deref`.
    ///
    /// Whoever owns the place calls this once, on the subtree it owns: the assignment
    /// that writes it, or the `&mut` that hands it out. Only the nodes that pass a place
    /// through are descended into -- `f(&mut x).field` writes the value `f` returned, not
    /// `x`, so nothing inside the call is marked.
    pub fn mark_mutable_place(&mut self) {
        match &mut self.kind {
            ExpressionKind::Unary(expression) => {
                if matches!(expression.syn_repr.op(), syn::UnOp::Deref(_)) {
                    expression.is_mutable_place = true;
                    expression.base.mark_mutable_place();
                }
            }
            ExpressionKind::FieldAccess(expression) => {
                expression.is_mutable_place = true;
                expression.base.mark_mutable_place();
            }
            ExpressionKind::Index(expression) => {
                expression.is_mutable_place = true;
                expression.base.mark_mutable_place();
            }
            ExpressionKind::Unsize(expression) => expression.base.mark_mutable_place(),
            ExpressionKind::Group(expression) => expression.inner.mark_mutable_place(),
            ExpressionKind::Parenthesized(expression) => expression.inner.mark_mutable_place(),
            _ => {}
        }
    }

    pub fn type_(&self) -> &Type {
        &self.type_
    }

    fn promote(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
        match &self.kind {
            ExpressionKind::Binary(expression) => {
                if let Some(output) = expression.promote(context)? {
                    self.kind = output.into();
                    *context.had_progress = true;
                }
            }
            ExpressionKind::Unary(expression) => {
                // Unlike the others, a deref does not promote to a bare call: it becomes
                // a dereference *of* one, so the kind arrives already built.
                if let Some(output) = expression.promote(context)? {
                    self.kind = output;
                    *context.had_progress = true;
                }
            }
            ExpressionKind::Index(expression) => {
                // Like a deref, an index does not promote to a bare call: it becomes
                // a dereference *of* one, so the kind arrives already built.
                if let Some(output) = expression.promote(context)? {
                    self.kind = output;
                    *context.had_progress = true;
                }
            }
            ExpressionKind::MethodCall(expression) => {
                if let Some(output) = expression.promote(context)? {
                    self.kind = output.into();
                    *context.had_progress = true;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        if context.strength >= 2 {
            results.add(self.promote(context));
        }
        let substituted_type = results.add_value(
            self.type_
                .substitute_params(
                    context.interpreter,
                    context.current_type_substitutions,
                    context.error_level,
                )
                .or_err_span(&self.syn_repr.span()),
        );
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
            ExpressionKind::Macro(e) => e.resolve(context, &self.type_),
            ExpressionKind::Match(e) => e.resolve(context, &self.type_),
            ExpressionKind::FunctionPointer(e) => e.resolve(context, &self.type_),
            ExpressionKind::LocalBindingValue(e) => e.resolve(context, &self.type_),
            ExpressionKind::UnitStructOrVariantValue(e) => e.resolve(context, &self.type_),
            ExpressionKind::Const(e) => e.resolve(context, &self.type_),
            ExpressionKind::ConstParameter(e) => e.resolve(context, &self.type_),
            ExpressionKind::Parenthesized(e) => e.resolve(context, &self.type_),
            ExpressionKind::Range(e) => e.resolve(context, &self.type_),
            ExpressionKind::Repeat(e) => e.resolve(context, &self.type_),
            ExpressionKind::Reference(e) => e.resolve(context, &self.type_),
            ExpressionKind::Return(e) => e.resolve(context, &self.type_),
            ExpressionKind::StructOrVariant(e) => e.resolve(context, &self.type_),
            ExpressionKind::Tuple(e) => e.resolve(context, &self.type_),
            ExpressionKind::WhileLoop(e) => e.resolve(context, &self.type_),
            ExpressionKind::Binary(e) => e.resolve(context, &self.type_),
            ExpressionKind::Unary(e) => e.resolve(context, &self.type_),
            ExpressionKind::Unsize(e) => e.resolve(context, &self.type_),
            ExpressionKind::Index(e) => e.resolve(context, &self.type_),
            ExpressionKind::MethodCall(e) => e.resolve(context, &self.type_),
        };
        results.add(result);
        // Resolving the kind above is what brings the operand types up to date with the
        // current substitutions, so this is the first point in the pass where promotion
        // can see them. Any error was already reported by the attempt before the
        // resolve, and this one only matters when it succeeds.
        let _ = self.promote(context);

        results.into()
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            kind: self.kind.substitute_params(context, mapping, error_level)?,
            type_: self
                .type_
                .substitute_params(context, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
            // Old stack frame indexes no longer apply because type sizes change
            // during type substitution.
        })
    }
}

impl ExpressionKind {
    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(match self {
            ExpressionKind::Array(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::Assign(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::Block(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::Break(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::Call(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::Cast(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::Continue(e) => ExpressionKind::Continue(e.clone()),
            ExpressionKind::FieldAccess(e) => {
                e.substitute_params(context, mapping, error_level)?.into()
            }
            ExpressionKind::ForLoop(e) => {
                e.substitute_params(context, mapping, error_level)?.into()
            }
            ExpressionKind::Group(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::Parenthesized(e) => {
                e.substitute_params(context, mapping, error_level)?.into()
            }
            ExpressionKind::Loop(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::If(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::Literal(e) => {
                e.substitute_params(context, mapping, error_level)?.into()
            }
            ExpressionKind::Macro(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::Match(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::FunctionPointer(e) => {
                e.substitute_params(context, mapping, error_level)?.into()
            }
            ExpressionKind::LocalBindingValue(e) => {
                e.substitute_params(context, mapping, error_level)?.into()
            }
            ExpressionKind::UnitStructOrVariantValue(e) => {
                e.substitute_params(context, mapping, error_level)?.into()
            }
            ExpressionKind::Const(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::ConstParameter(e) => {
                e.substitute_params(context, mapping, error_level)?.into()
            }
            ExpressionKind::Range(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::Repeat(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::Reference(e) => {
                e.substitute_params(context, mapping, error_level)?.into()
            }
            ExpressionKind::Return(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::StructOrVariant(e) => {
                e.substitute_params(context, mapping, error_level)?.into()
            }
            ExpressionKind::Tuple(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::WhileLoop(e) => {
                e.substitute_params(context, mapping, error_level)?.into()
            }
            ExpressionKind::Binary(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::Unary(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::Unsize(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::Index(e) => e.substitute_params(context, mapping, error_level)?.into(),
            ExpressionKind::MethodCall(e) => {
                e.substitute_params(context, mapping, error_level)?.into()
            }
        })
    }

    /// Returns `true` if the expression kind is [`Block`].
    ///
    /// [`Block`]: ExpressionKind::Block
    #[must_use]
    pub fn is_block(&self) -> bool {
        matches!(self, Self::Block(..))
    }

    /// Returns `true` if the expression kind is [`If`].
    ///
    /// [`If`]: ExpressionKind::If
    #[must_use]
    pub fn is_if(&self) -> bool {
        matches!(self, Self::If(..))
    }
}
