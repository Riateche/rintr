mod array;
mod assign;
mod binary;
mod block;
mod break_;
mod call;
mod cast;
mod closure;
mod const_;
mod const_parameter;
mod deref;
mod field_access;
mod for_loop;
mod function_pointer;
mod group;
mod if_;
mod if_let;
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
mod try_;
mod tuple;
mod unary;
mod unit_struct_or_variant_value;
mod unsize;
mod while_loop;

pub use self::{
    cast::{CastAction, NumberSource, NumberTarget},
    deref::{coerce_deref, coerce_pointer},
    function_pointer::FunctionPointerExpression,
    macro_::MacroKind,
    struct_or_variant::StructOrVariantExpression,
};

// Every expression kind is named here to build `ExpressionKind`; the kinds themselves
// stay inside this module.
use {
    self::{
        array::ArrayExpression, assign::AssignExpression, binary::BinaryExpression,
        block::BlockExpression, break_::BreakExpression, call::CallExpression,
        cast::CastExpression, const_::ConstExpression, field_access::FieldAccessExpression,
        for_loop::ForLoopExpression, group::GroupExpression, if_::IfExpression,
        if_let::IfLetExpression, index::IndexExpression, literal::LiteralExpression,
        local_binding_value::LocalBindingValueExpression, loop_::LoopExpression,
        macro_::MacroExpression, match_::MatchExpression, method_call::MethodCallExpression,
        parenthesized::ParenthesizedExpression, path::parse_path_expression,
        range::RangeExpression, reference::ReferenceExpression, repeat::RepeatExpression,
        return_::ReturnExpression, tuple::TupleExpression, unary::UnaryExpression,
        unit_struct_or_variant_value::UnitStructOrVariantValueExpression, unsize::UnsizeExpression,
        while_loop::WhileLoopExpression,
    },
    crate::{
        bail,
        definitions::SubstitutionContext,
        error::{Result, ResultCollector, WithErrSpan, unsupported},
        scoped,
        type_::{RefType, Type},
        type_check::{
            block::Block,
            context::AnalysisContext,
            expression::{
                closure::ClosureExpression, const_parameter::ConstParameterExpression,
                try_::desugar_try_operator,
            },
        },
    },
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum ExpressionKind {
    Array(ArrayExpression),
    Assign(AssignExpression),
    Block(BlockExpression),
    Break(BreakExpression),
    Call(CallExpression),
    Cast(CastExpression),
    Closure(ClosureExpression),
    Continue(ContinueExpression),
    FieldAccess(FieldAccessExpression),
    ForLoop(ForLoopExpression),
    // Preseved to track attributes.
    Group(GroupExpression),
    Parenthesized(ParenthesizedExpression),

    Loop(LoopExpression),
    If(IfExpression),
    IfLet(IfLetExpression),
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

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct Expression {
    pub kind: ExpressionKind,
    pub type_: Type,
    /// Where the expression was written.
    ///
    /// The `syn` node itself is not kept: see [`crate::scoped`] for why. Everything a node
    /// needs beyond a span -- an operator, a member, a label -- sits on its kind.
    pub span: Span,
}

/// `continue`, with the label it names.
///
/// Carries no `syn` node: the label and the span are all lowering reads.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContinueExpression {
    pub label: Option<syn::Lifetime>,
    pub span: Span,
}

impl Expression {
    /// Build the typed tree for one expression of the [scoped tree](crate::scoped).
    ///
    /// Every scope comes off the node; none is derived from the syntax here. Destructuring
    /// the kind in this one match is what lets each constructor take exactly the parts it
    /// needs, with no sub-expression found by position and none that can be forgotten.
    pub fn new(node: &scoped::Expr, context: &mut AnalysisContext<'_>) -> Result<Self> {
        use crate::scoped::ExprKind as K;
        let span = &node.span;
        let expr = Self {
            kind: match &node.kind {
                K::Array { elements } => ArrayExpression::new(span, elements, context)?.into(),
                K::Assign { left, right } => {
                    AssignExpression::new(span, left, right, context)?.into()
                }
                K::Binary { op, left, right } => {
                    BinaryExpression::new(span, op, left, right, context)?.into()
                }
                K::Block {
                    label,
                    scope,
                    block,
                } => BlockExpression::new(span, label.as_ref(), scope, block, context)?.into(),
                K::Break { label, value } => {
                    BreakExpression::new(span, label.as_ref(), value.as_deref(), context)?.into()
                }
                K::Call {
                    func_span,
                    callable,
                    arguments,
                } => {
                    CallExpression::from_call(span, func_span, callable, arguments, context)?.into()
                }
                K::Cast {
                    ty,
                    ty_span,
                    as_span,
                    base,
                } => CastExpression::new(span, ty, ty_span, as_span, base, context)?.into(),
                // A closure has a scope and a body in the scoped tree, but analysis cannot
                // build a typed tree for one yet.
                K::Closure {
                    scope,
                    body,
                    move_,
                    arguments: inputs,
                    return_type,
                    spans,
                    ..
                } => ClosureExpression::new(
                    spans,
                    scope,
                    move_.as_ref(),
                    inputs,
                    return_type,
                    body,
                    context,
                )?
                .into(),
                K::Continue { label } => ContinueExpression {
                    label: label.clone(),
                    span: span.clone(),
                }
                .into(),
                K::FieldAccess {
                    member,
                    base_span,
                    base,
                } => FieldAccessExpression::new(span, member, base_span, base, context)?.into(),
                K::ForLoop {
                    label,
                    pat,
                    scope,
                    iterator,
                    body,
                } => ForLoopExpression::new(
                    span,
                    label.as_ref(),
                    pat,
                    scope,
                    iterator,
                    body,
                    context,
                )?
                .into(),
                K::Group { inner } => GroupExpression::new(span, inner, context)?.into(),
                K::If {
                    scope,
                    condition,
                    then,
                    else_,
                } => IfExpression::new(span, scope, condition, then, else_.as_deref(), context)?
                    .into(),
                K::IfLet {
                    pat,
                    scope,
                    scrutinee,
                    then,
                    else_,
                } => IfLetExpression::new(
                    span,
                    pat,
                    scope,
                    scrutinee,
                    then,
                    else_.as_deref(),
                    context,
                )?
                .into(),
                K::Index {
                    bracket_span,
                    base,
                    index,
                } => IndexExpression::new(span, bracket_span, base, index, context)?.into(),
                K::Literal { lit } => LiteralExpression::new(span, lit, context)?.into(),
                K::Loop { label, scope, body } => {
                    LoopExpression::new(span, label.as_ref(), scope, body, context)?.into()
                }
                K::Macro { mac, arguments } => {
                    MacroExpression::new(span, mac, arguments.as_deref(), context)?.into()
                }
                K::Match { scrutinee, arms } => {
                    MatchExpression::new(span, scrutinee, arms, context)?.into()
                }
                K::MethodCall {
                    method,
                    turbofish,
                    receiver,
                    arguments,
                } => MethodCallExpression::new(
                    span,
                    method,
                    turbofish.as_ref(),
                    receiver,
                    arguments,
                    context,
                )?
                .into(),
                K::Parenthesized { inner } => {
                    ParenthesizedExpression::new(span, inner, context)?.into()
                }
                K::Path { path } => parse_path_expression(span, path, context)?,
                K::Range { start, end } => {
                    RangeExpression::new(span, start.as_deref(), end.as_deref(), context)?.into()
                }
                K::Reference { is_mutable, base } => {
                    ReferenceExpression::new(span, *is_mutable, base, context)?.into()
                }
                K::Repeat { len, value } => {
                    RepeatExpression::new(span, len, value, context)?.into()
                }
                K::Return { value } => {
                    ReturnExpression::new(span, value.as_deref(), context)?.into()
                }
                K::StructOrVariant {
                    qself,
                    path,
                    fields,
                    rest,
                } => StructOrVariantExpression::new(
                    span,
                    qself.as_ref(),
                    path,
                    fields,
                    rest.as_deref(),
                    context,
                )?
                .into(),
                K::Try {
                    question_span,
                    base_span,
                    base,
                } => desugar_try_operator(span, question_span, base_span, base, context)?,
                K::Tuple { fields } => TupleExpression::new(span, fields, context)?.into(),
                K::Unary { op, base } => UnaryExpression::new(span, op, base, context)?.into(),
                K::While {
                    label,
                    while_span,
                    scope,
                    condition,
                    body,
                } => WhileLoopExpression::new(
                    span,
                    label.as_ref(),
                    while_span,
                    scope,
                    condition,
                    body,
                    context,
                )?
                .into(),
                K::Unsupported(what) => {
                    bail!(unsupported(span, what.description(), context.error_level))
                }
            },
            type_: Type::Unknown(context.create_unknown_type()),
            span: node.span.clone(),
        };
        Ok(expr)
    }

    pub fn new_reference(target: Expression, is_mutable: bool) -> Self {
        Expression {
            type_: RefType::new(target.type_.clone(), is_mutable).into(),
            span: target.span.clone(),
            kind: ExpressionKind::Reference(ReferenceExpression {
                span: target.span.clone(),
                is_mutable,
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
                if matches!(expression.op, syn::UnOp::Deref(_)) {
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
        let mut results = ResultCollector::new(context.error_level, &self.span);
        if context.strength >= 2 {
            results.add(self.promote(context));
        }
        let substituted_type = results.add_value(
            self.type_
                .substitute_params(context.substitution(context.current_type_substitutions))
                .or_err_span(&self.span),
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
            ExpressionKind::Closure(e) => e.resolve(context, &self.type_),
            // TODO: verify label
            ExpressionKind::Continue(_e) => Ok(()),
            ExpressionKind::FieldAccess(e) => e.resolve(context, &self.type_),
            ExpressionKind::ForLoop(e) => e.resolve(context, &self.type_),
            ExpressionKind::Group(e) => e.resolve(context, &self.type_),
            ExpressionKind::Loop(e) => e.resolve(context, &self.type_),
            ExpressionKind::If(e) => e.resolve(context, &self.type_),
            ExpressionKind::IfLet(e) => e.resolve(context, &self.type_),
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

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            kind: self.kind.substitute_params(context)?,
            type_: self.type_.substitute_params(context)?,
            span: self.span.clone(),
            // Old stack frame indexes no longer apply because type sizes change
            // during type substitution.
        })
    }

    pub fn visit_expressions(
        &self,
        visitor: &mut impl FnMut(&Expression) -> Result<()>,
    ) -> Result<()> {
        visitor(self)?;
        match &self.kind {
            ExpressionKind::Array(e) => {
                for expr in &e.elements {
                    expr.visit_expressions(visitor)?;
                }
            }
            ExpressionKind::Assign(e) => {
                e.left.visit_expressions(visitor)?;
                e.right.visit_expressions(visitor)?;
            }
            ExpressionKind::Block(e) => e.block.visit_expressions(visitor)?,
            ExpressionKind::Break(e) => {
                if let Some(expr) = &e.value {
                    expr.visit_expressions(visitor)?;
                }
            }
            ExpressionKind::Call(e) => {
                e.callable.visit_expressions(visitor)?;
                for expr in &e.arguments {
                    expr.visit_expressions(visitor)?;
                }
            }
            ExpressionKind::Cast(e) => e.base.visit_expressions(visitor)?,
            ExpressionKind::Closure(e) => e.body.visit_expressions(visitor)?,
            ExpressionKind::FieldAccess(e) => e.base.visit_expressions(visitor)?,
            ExpressionKind::ForLoop(e) => {
                e.iterator.visit_expressions(visitor)?;
                e.body.visit_expressions(visitor)?;
            }
            ExpressionKind::Group(e) => e.inner.visit_expressions(visitor)?,
            ExpressionKind::Parenthesized(e) => e.inner.visit_expressions(visitor)?,
            ExpressionKind::Loop(e) => e.body.visit_expressions(visitor)?,
            ExpressionKind::If(e) => {
                e.condition.visit_expressions(visitor)?;
                e.then.visit_expressions(visitor)?;
                if let Some(expr) = &e.else_ {
                    expr.visit_expressions(visitor)?;
                }
            }
            ExpressionKind::IfLet(e) => {
                e.scrutinee.visit_expressions(visitor)?;
                e.then.visit_expressions(visitor)?;
                if let Some(expr) = &e.else_ {
                    expr.visit_expressions(visitor)?;
                }
            }
            ExpressionKind::Macro(e) => {
                for expr in &e.arguments {
                    expr.visit_expressions(visitor)?;
                }
            }
            ExpressionKind::Match(e) => {
                e.base.visit_expressions(visitor)?;
                for arm in &e.arms {
                    if let Some(expr) = &arm.guard {
                        expr.visit_expressions(visitor)?;
                    }
                    arm.body.visit_expressions(visitor)?;
                }
            }
            ExpressionKind::Range(e) => {
                if let Some(expr) = &e.start {
                    expr.visit_expressions(visitor)?;
                }
                if let Some(expr) = &e.end {
                    expr.visit_expressions(visitor)?;
                }
            }
            ExpressionKind::Repeat(e) => e.value.visit_expressions(visitor)?,
            ExpressionKind::Reference(e) => e.base.visit_expressions(visitor)?,
            ExpressionKind::Return(e) => {
                if let Some(expr) = &e.value {
                    expr.visit_expressions(visitor)?;
                }
            }
            ExpressionKind::StructOrVariant(e) => {
                for field in &e.fields {
                    field.value.visit_expressions(visitor)?;
                }
                if let Some(expr) = &e.rest {
                    expr.visit_expressions(visitor)?;
                }
            }
            ExpressionKind::Tuple(e) => {
                for expr in &e.fields {
                    expr.visit_expressions(visitor)?;
                }
            }
            ExpressionKind::WhileLoop(e) => {
                e.condition.visit_expressions(visitor)?;
                e.body.visit_expressions(visitor)?;
            }
            ExpressionKind::Binary(e) => {
                e.left.visit_expressions(visitor)?;
                e.right.visit_expressions(visitor)?;
            }
            ExpressionKind::Unary(e) => e.base.visit_expressions(visitor)?,
            ExpressionKind::Unsize(e) => e.base.visit_expressions(visitor)?,
            ExpressionKind::Index(e) => {
                e.base.visit_expressions(visitor)?;
                e.index.visit_expressions(visitor)?;
            }
            ExpressionKind::MethodCall(e) => {
                e.receiver.visit_expressions(visitor)?;
                for expr in &e.arguments {
                    expr.visit_expressions(visitor)?;
                }
            }
            ExpressionKind::Continue(_)
            | ExpressionKind::FunctionPointer(_)
            | ExpressionKind::Literal(_)
            | ExpressionKind::LocalBindingValue(_)
            | ExpressionKind::UnitStructOrVariantValue(_)
            | ExpressionKind::Const(_)
            | ExpressionKind::ConstParameter(_) => {}
        }
        Ok(())
    }

    pub fn visit_expressions_mut(
        &mut self,
        visitor: &mut impl FnMut(&mut Expression) -> Result<()>,
    ) -> Result<()> {
        visitor(self)?;
        match &mut self.kind {
            ExpressionKind::Array(e) => {
                for expr in &mut e.elements {
                    expr.visit_expressions_mut(visitor)?;
                }
            }
            ExpressionKind::Assign(e) => {
                e.left.visit_expressions_mut(visitor)?;
                e.right.visit_expressions_mut(visitor)?;
            }
            ExpressionKind::Block(e) => e.block.visit_expressions_mut(visitor)?,
            ExpressionKind::Break(e) => {
                if let Some(expr) = &mut e.value {
                    expr.visit_expressions_mut(visitor)?;
                }
            }
            ExpressionKind::Call(e) => {
                e.callable.visit_expressions_mut(visitor)?;
                for expr in &mut e.arguments {
                    expr.visit_expressions_mut(visitor)?;
                }
            }
            ExpressionKind::Cast(e) => e.base.visit_expressions_mut(visitor)?,
            ExpressionKind::Closure(e) => e.body.visit_expressions_mut(visitor)?,
            ExpressionKind::FieldAccess(e) => e.base.visit_expressions_mut(visitor)?,
            ExpressionKind::ForLoop(e) => {
                e.iterator.visit_expressions_mut(visitor)?;
                e.body.visit_expressions_mut(visitor)?;
            }
            ExpressionKind::Group(e) => e.inner.visit_expressions_mut(visitor)?,
            ExpressionKind::Parenthesized(e) => e.inner.visit_expressions_mut(visitor)?,
            ExpressionKind::Loop(e) => e.body.visit_expressions_mut(visitor)?,
            ExpressionKind::If(e) => {
                e.condition.visit_expressions_mut(visitor)?;
                e.then.visit_expressions_mut(visitor)?;
                if let Some(expr) = &mut e.else_ {
                    expr.visit_expressions_mut(visitor)?;
                }
            }
            ExpressionKind::IfLet(e) => {
                e.scrutinee.visit_expressions_mut(visitor)?;
                e.then.visit_expressions_mut(visitor)?;
                if let Some(expr) = &mut e.else_ {
                    expr.visit_expressions_mut(visitor)?;
                }
            }
            ExpressionKind::Macro(e) => {
                for expr in &mut e.arguments {
                    expr.visit_expressions_mut(visitor)?;
                }
            }
            ExpressionKind::Match(e) => {
                e.base.visit_expressions_mut(visitor)?;
                for arm in &mut e.arms {
                    if let Some(expr) = &mut arm.guard {
                        expr.visit_expressions_mut(visitor)?;
                    }
                    arm.body.visit_expressions_mut(visitor)?;
                }
            }
            ExpressionKind::Range(e) => {
                if let Some(expr) = &mut e.start {
                    expr.visit_expressions_mut(visitor)?;
                }
                if let Some(expr) = &mut e.end {
                    expr.visit_expressions_mut(visitor)?;
                }
            }
            ExpressionKind::Repeat(e) => e.value.visit_expressions_mut(visitor)?,
            ExpressionKind::Reference(e) => e.base.visit_expressions_mut(visitor)?,
            ExpressionKind::Return(e) => {
                if let Some(expr) = &mut e.value {
                    expr.visit_expressions_mut(visitor)?;
                }
            }
            ExpressionKind::StructOrVariant(e) => {
                for field in &mut e.fields {
                    field.value.visit_expressions_mut(visitor)?;
                }
                if let Some(expr) = &mut e.rest {
                    expr.visit_expressions_mut(visitor)?;
                }
            }
            ExpressionKind::Tuple(e) => {
                for expr in &mut e.fields {
                    expr.visit_expressions_mut(visitor)?;
                }
            }
            ExpressionKind::WhileLoop(e) => {
                e.condition.visit_expressions_mut(visitor)?;
                e.body.visit_expressions_mut(visitor)?;
            }
            ExpressionKind::Binary(e) => {
                e.left.visit_expressions_mut(visitor)?;
                e.right.visit_expressions_mut(visitor)?;
            }
            ExpressionKind::Unary(e) => e.base.visit_expressions_mut(visitor)?,
            ExpressionKind::Unsize(e) => e.base.visit_expressions_mut(visitor)?,
            ExpressionKind::Index(e) => {
                e.base.visit_expressions_mut(visitor)?;
                e.index.visit_expressions_mut(visitor)?;
            }
            ExpressionKind::MethodCall(e) => {
                e.receiver.visit_expressions_mut(visitor)?;
                for expr in &mut e.arguments {
                    expr.visit_expressions_mut(visitor)?;
                }
            }
            ExpressionKind::Continue(_)
            | ExpressionKind::FunctionPointer(_)
            | ExpressionKind::Literal(_)
            | ExpressionKind::LocalBindingValue(_)
            | ExpressionKind::UnitStructOrVariantValue(_)
            | ExpressionKind::Const(_)
            | ExpressionKind::ConstParameter(_) => {}
        }
        Ok(())
    }

    pub fn visit_blocks(&self, visitor: &mut impl FnMut(&Block) -> Result<()>) -> Result<()> {
        self.visit_expressions(&mut |expr| {
            match &expr.kind {
                ExpressionKind::Block(expr) => {
                    expr.block.visit_blocks(visitor)?;
                }
                ExpressionKind::ForLoop(expr) => {
                    expr.body.visit_blocks(visitor)?;
                }
                ExpressionKind::Loop(expr) => {
                    expr.body.visit_blocks(visitor)?;
                }
                ExpressionKind::If(expr) => {
                    expr.then.visit_blocks(visitor)?;
                }
                ExpressionKind::IfLet(expr) => {
                    expr.then.visit_blocks(visitor)?;
                }
                ExpressionKind::WhileLoop(expr) => {
                    expr.body.visit_blocks(visitor)?;
                }
                _ => {}
            }
            Ok(())
        })
    }

    pub fn visit_blocks_mut(
        &mut self,
        visitor: &mut impl FnMut(&mut Block) -> Result<()>,
    ) -> Result<()> {
        self.visit_expressions_mut(&mut |expr| {
            match &mut expr.kind {
                ExpressionKind::Block(expr) => {
                    expr.block.visit_blocks_mut(visitor)?;
                }
                ExpressionKind::ForLoop(expr) => {
                    expr.body.visit_blocks_mut(visitor)?;
                }
                ExpressionKind::Loop(expr) => {
                    expr.body.visit_blocks_mut(visitor)?;
                }
                ExpressionKind::If(expr) => {
                    expr.then.visit_blocks_mut(visitor)?;
                }
                ExpressionKind::IfLet(expr) => {
                    expr.then.visit_blocks_mut(visitor)?;
                }
                ExpressionKind::WhileLoop(expr) => {
                    expr.body.visit_blocks_mut(visitor)?;
                }
                _ => {}
            }
            Ok(())
        })
    }
}

impl ExpressionKind {
    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(match self {
            ExpressionKind::Array(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Assign(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Block(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Break(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Call(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Cast(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Closure(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Continue(e) => ExpressionKind::Continue(e.clone()),
            ExpressionKind::FieldAccess(e) => e.substitute_params(context)?.into(),
            ExpressionKind::ForLoop(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Group(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Parenthesized(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Loop(e) => e.substitute_params(context)?.into(),
            ExpressionKind::If(e) => e.substitute_params(context)?.into(),
            ExpressionKind::IfLet(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Literal(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Macro(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Match(e) => e.substitute_params(context)?.into(),
            ExpressionKind::FunctionPointer(e) => e.substitute_params(context)?.into(),
            ExpressionKind::LocalBindingValue(e) => e.substitute_params(context)?.into(),
            ExpressionKind::UnitStructOrVariantValue(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Const(e) => e.substitute_params(context)?.into(),
            ExpressionKind::ConstParameter(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Range(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Repeat(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Reference(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Return(e) => e.substitute_params(context)?.into(),
            ExpressionKind::StructOrVariant(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Tuple(e) => e.substitute_params(context)?.into(),
            ExpressionKind::WhileLoop(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Binary(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Unary(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Unsize(e) => e.substitute_params(context)?.into(),
            ExpressionKind::Index(e) => e.substitute_params(context)?.into(),
            ExpressionKind::MethodCall(e) => e.substitute_params(context)?.into(),
        })
    }

    /// Returns `true` if the expression kind is [`Block`].
    ///
    /// [`Block`]: ExpressionKind::Block
    #[must_use]
    pub fn is_block(&self) -> bool {
        matches!(self, Self::Block(..))
    }

    /// Returns `true` if the expression kind is one of the two kinds of `if`.
    ///
    /// Both are what an `else` branch is allowed to be, which is all this answers.
    #[must_use]
    pub fn is_if(&self) -> bool {
        matches!(self, Self::If(..) | Self::IfLet(..))
    }
}
