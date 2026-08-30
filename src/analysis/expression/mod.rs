mod array;
mod assign;
mod binary;
mod block;
mod break_;
mod call;
mod cast;
mod const_;
mod field_access;
mod for_loop;
mod function_pointer;
mod group;
mod if_;
mod index;
mod literal;
mod local_binding_value;
mod loop_;
mod macro_;
mod match_;
mod method_call;
mod parenthesized;
mod path;
mod range;
mod reference;
mod return_;
mod struct_or_variant;
mod tuple;
mod unary;
mod unit_struct_or_variant_value;
mod while_loop;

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
        return_::ReturnExpression,
        struct_or_variant::StructOrVariantExpression,
        tuple::TupleExpression,
        unary::UnaryExpression,
        unit_struct_or_variant_value::UnitStructOrVariantValueExpression,
        while_loop::WhileLoopExpression,
    },
    crate::{
        Context,
        analysis::{
            LocalBindingIdent, PopulateStackSpaceContext,
            context::AnalysisContext,
            expression::{assign::SynExprAssign, unary::SynExprUnary},
            local::Local,
        },
        bail,
        context::InterpreterContext,
        error::{ErrorLevel, Result, ResultCollector, unsupported},
        execution::{ContinueRequest, ExecutionContext, ExpressionOutput},
        type_::Type,
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{mem, ops::Range},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
enum ExpressionKind {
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
    Range(RangeExpression),
    Reference(ReferenceExpression),
    Return(ReturnExpression),
    StructOrVariant(StructOrVariantExpression),
    Tuple(TupleExpression),
    WhileLoop(WhileLoopExpression),
    // `BinaryExpression`, `UnaryExpression`, `IndexExpression`, `MethodCallExpression`
    // should be promoted to `CallExpression` + `FunctionPointerExpression` (as `callable` field).
    Binary(BinaryExpression),
    Unary(UnaryExpression),
    Index(IndexExpression),
    MethodCall(MethodCallExpression),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Expression {
    kind: ExpressionKind,
    pub type_: Type,
    pub syn_repr: syn::Expr,
    pub stack_frame_slice: Option<Range<usize>>,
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
                syn::Expr::Infer(expr) => {
                    bail!(unsupported(expr, "const generics", context.error_level))
                }
                syn::Expr::Let(_expr) => bail!(context.error_level, "unexpected let expression"),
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
            stack_frame_slice: None,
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
            stack_frame_slice: None,
        }
    }

    pub fn new_dereference(target: Expression) -> Result<Self> {
        let target_type = target.type_.ref_target().context(
            ErrorLevel::Detailed,
            "Expression::new_dereference: not a ref",
        )?;
        Ok(Expression {
            type_: target_type.clone(),
            syn_repr: target.syn_repr.clone(),
            kind: ExpressionKind::Unary(UnaryExpression {
                syn_repr: SynExprUnary::AutoDeref(target.syn_repr.clone()),
                base: Box::new(target),
            }),
            stack_frame_slice: None,
        })
    }

    pub fn new_local_value(ident: LocalBindingIdent, type_: Type, syn_expr: syn::Expr) -> Self {
        Self {
            kind: ExpressionKind::LocalBindingValue(LocalBindingValueExpression {
                binding_ident: ident.clone(),
                syn_repr: syn_expr.clone().into(),
            }),
            type_,
            syn_repr: syn_expr,
            stack_frame_slice: None,
        }
    }

    pub fn new_assign(ident: LocalBindingIdent, expression: Expression) -> Self {
        let left = Expression::new_local_value(
            ident,
            expression.type_.clone(),
            expression.syn_repr.clone(),
        );
        Self {
            type_: Type::UNIT,
            syn_repr: expression.syn_repr.clone(),
            stack_frame_slice: None,
            kind: ExpressionKind::Assign(AssignExpression {
                syn_repr: SynExprAssign::Generated(expression.syn_repr.clone()),
                left: Box::new(left),
                right: Box::new(expression),
            }),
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
                if let Some(output) = expression.promote(context)? {
                    self.kind = output.into();
                    *context.had_progress = true;
                }
            }
            ExpressionKind::Index(_) => {
                // TODO: impl index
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
            ExpressionKind::Macro(e) => e.resolve(context, &self.type_),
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
        // Resolving the kind above is what brings the operand types up to date with the
        // current substitutions, so this is the first point in the pass where promotion
        // can see them. Any error was already reported by the attempt before the
        // resolve, and this one only matters when it succeeds.
        let _ = self.promote(context);

        results.into()
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let context = &mut ExecutionContext {
            interpreter: context.interpreter,
            memory: context.memory,
            stdout: context.stdout,
            frame: context.frame,
            error_level: context.error_level,
            self_stack_frame_slice: self.stack_frame_slice.clone(),
            self_type: Some(&self.type_),
        };
        let output = match &self.kind {
            ExpressionKind::Array(e) => e.execute(context),
            ExpressionKind::Assign(e) => e.execute(context),
            ExpressionKind::Block(e) => e.execute(context),
            ExpressionKind::Break(e) => e.execute(context),
            ExpressionKind::Call(e) => e.execute(context),
            ExpressionKind::Cast(e) => e.execute(context),
            ExpressionKind::Continue(e) => Ok(ExpressionOutput::Continue(ContinueRequest {
                span: e.span().into_owned(),
                label: e.label.clone().map(Into::into),
            })),
            ExpressionKind::FieldAccess(e) => e.execute(context),
            ExpressionKind::ForLoop(e) => e.execute(context),
            ExpressionKind::Group(e) => e.inner.execute(context),
            ExpressionKind::Parenthesized(e) => e.inner.execute(context),
            ExpressionKind::Loop(e) => e.execute(context),
            ExpressionKind::If(e) => e.execute(context),
            ExpressionKind::Literal(e) => e.execute(context),
            ExpressionKind::Macro(e) => e.execute(context),
            ExpressionKind::Match(e) => e.execute(context),
            ExpressionKind::FunctionPointer(e) => e.execute(context),
            ExpressionKind::LocalBindingValue(e) => e.execute(context),
            ExpressionKind::UnitStructOrVariantValue(e) => e.execute(context),
            ExpressionKind::Const(e) => e.execute(context),
            ExpressionKind::Range(e) => e.execute(context),
            ExpressionKind::Reference(e) => e.execute(context),
            ExpressionKind::Return(e) => e.execute(context),
            ExpressionKind::StructOrVariant(e) => e.execute(context),
            ExpressionKind::Tuple(e) => e.execute(context),
            ExpressionKind::WhileLoop(e) => e.execute(context),
            ExpressionKind::Binary(e) => e.execute(context),
            ExpressionKind::Unary(e) => e.execute(context),
            ExpressionKind::Index(e) => e.execute(context),
            ExpressionKind::MethodCall(e) => e.execute(context),
        }?;
        Ok(output)
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            kind: self
                .kind
                .substitute_params(context, span, mapping, error_level)?,
            type_: self
                .type_
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
            // Old stack frame indexes no longer apply because type sizes change
            // during type substitution.
            stack_frame_slice: None,
        })
    }

    pub fn try_for_each_expression<F>(&mut self, f: &mut F) -> Result<()>
    where
        F: FnMut(&mut Expression) -> Result<()>,
    {
        f(self)?;
        match &mut self.kind {
            ExpressionKind::Array(expression) => {
                for expression in &mut expression.elements {
                    expression.try_for_each_expression(f)?;
                }
            }
            ExpressionKind::Assign(expression) => {
                expression.left.try_for_each_expression(f)?;
                expression.right.try_for_each_expression(f)?;
            }
            ExpressionKind::Block(expression) => {
                expression.block.try_for_each_expression(f)?;
            }
            ExpressionKind::Break(expression) => {
                if let Some(expression) = &mut expression.value {
                    expression.try_for_each_expression(f)?;
                }
            }
            ExpressionKind::Call(expression) => {
                expression.callable.try_for_each_expression(f)?;
                for expression in &mut expression.arguments {
                    expression.try_for_each_expression(f)?;
                }
            }
            ExpressionKind::Cast(expression) => {
                expression.base.try_for_each_expression(f)?;
            }
            ExpressionKind::Continue(_) => {}
            ExpressionKind::FieldAccess(expression) => {
                expression.base.try_for_each_expression(f)?;
            }
            ExpressionKind::ForLoop(expression) => {
                expression.iterator.try_for_each_expression(f)?;
                expression.body.try_for_each_expression(f)?;
            }
            ExpressionKind::Group(expression) => expression.inner.try_for_each_expression(f)?,
            ExpressionKind::Parenthesized(expression) => {
                expression.inner.try_for_each_expression(f)?
            }
            ExpressionKind::Loop(expression) => {
                expression.body.try_for_each_expression(f)?;
            }
            ExpressionKind::If(expression) => {
                expression.condition.try_for_each_expression(f)?;
                expression.then.try_for_each_expression(f)?;
                if let Some(expression) = &mut expression.else_ {
                    expression.try_for_each_expression(f)?;
                }
            }
            ExpressionKind::Literal(_) => {}
            ExpressionKind::Macro(expression) => {
                for expression in &mut expression.arguments {
                    expression.try_for_each_expression(f)?;
                }
            }
            ExpressionKind::Match(expression) => {
                expression.base.try_for_each_expression(f)?;
                for arm in &mut expression.arms {
                    if let Some(expression) = &mut arm.guard {
                        expression.try_for_each_expression(f)?;
                    }
                    arm.body.try_for_each_expression(f)?;
                }
            }
            ExpressionKind::Range(expression) => {
                if let Some(expression) = &mut expression.start {
                    expression.try_for_each_expression(f)?;
                }
                if let Some(expression) = &mut expression.end {
                    expression.try_for_each_expression(f)?;
                }
            }
            ExpressionKind::Reference(expression) => {
                expression.base.try_for_each_expression(f)?;
            }
            ExpressionKind::Return(expression) => {
                if let Some(expression) = &mut expression.value {
                    expression.try_for_each_expression(f)?;
                }
            }
            ExpressionKind::StructOrVariant(expression) => {
                for field in &mut expression.fields {
                    field.value.try_for_each_expression(f)?;
                }
                if let Some(expression) = &mut expression.rest {
                    expression.try_for_each_expression(f)?;
                }
            }
            ExpressionKind::Tuple(expression) => {
                for expression in &mut expression.fields {
                    expression.try_for_each_expression(f)?;
                }
            }
            ExpressionKind::WhileLoop(expression) => {
                expression.condition.try_for_each_expression(f)?;
                expression.body.try_for_each_expression(f)?;
            }
            ExpressionKind::Binary(expression) => {
                expression.left.try_for_each_expression(f)?;
                expression.right.try_for_each_expression(f)?;
            }
            ExpressionKind::Unary(expression) => {
                expression.base.try_for_each_expression(f)?;
            }
            ExpressionKind::Index(expression) => {
                expression.base.try_for_each_expression(f)?;
                expression.index.try_for_each_expression(f)?;
            }
            ExpressionKind::MethodCall(expression) => {
                expression.receiver.try_for_each_expression(f)?;
                for expression in &mut expression.arguments {
                    expression.try_for_each_expression(f)?;
                }
            }
            ExpressionKind::FunctionPointer(_)
            | ExpressionKind::LocalBindingValue(_)
            | ExpressionKind::UnitStructOrVariantValue(_)
            | ExpressionKind::Const(_) => {}
        }
        Ok(())
    }

    pub fn populate_stack_space(
        &mut self,
        context: &mut PopulateStackSpaceContext<'_>,
    ) -> Result<()> {
        self.try_for_each_expression(&mut |expr| {
            expr.stack_frame_slice = None;
            match &mut expr.kind {
                ExpressionKind::Array(_) => {
                    bail!(unsupported(&expr.syn_repr, "array", ErrorLevel::Detailed))
                }
                ExpressionKind::Range(_) => {
                    bail!(unsupported(&expr.syn_repr, "range", ErrorLevel::Detailed))
                }

                ExpressionKind::ForLoop(expr) => {
                    expr.pattern.populate_stack_space(context)?;
                }
                ExpressionKind::Match(expr) => {
                    for arm in &mut expr.arms {
                        arm.pattern.populate_stack_space(context)?;
                    }
                }
                ExpressionKind::Assign(_)
                | ExpressionKind::Break(_)
                | ExpressionKind::Continue(_)
                | ExpressionKind::FieldAccess(_)
                | ExpressionKind::Group(_)
                | ExpressionKind::Parenthesized(_)
                | ExpressionKind::Macro(_)
                | ExpressionKind::Return(_)
                | ExpressionKind::LocalBindingValue(_)
                | ExpressionKind::Index(_)
                | ExpressionKind::MethodCall(_)
                | ExpressionKind::Binary(_) => {}

                ExpressionKind::Call(_)
                | ExpressionKind::Cast(_)
                | ExpressionKind::Literal(_)
                | ExpressionKind::FunctionPointer(_)
                | ExpressionKind::UnitStructOrVariantValue(_)
                | ExpressionKind::Const(_)
                | ExpressionKind::Reference(_)
                | ExpressionKind::StructOrVariant(_)
                | ExpressionKind::Tuple(_)
                | ExpressionKind::Unary(_)
                | ExpressionKind::Block(_)
                | ExpressionKind::Loop(_)
                | ExpressionKind::If(_)
                | ExpressionKind::WhileLoop(_) => {
                    let size = expr
                        .type_
                        .byte_size(context.interpreter, &expr.syn_repr.span())?;
                    expr.stack_frame_slice = Some(context.reserve(size));
                }
            }
            Ok(())
        })
    }

    /// Extract every temporary sub-expression that this expression evaluates on its way
    /// to producing a value, replacing each with a read of a fresh local. The returned
    /// locals are meant to be bound, in order, right before this expression runs.
    ///
    /// Sub-expressions that live inside a block are left alone: a block's temporaries
    /// belong to that block, and hoisting them out would give them the wrong lifetime,
    /// or evaluate them when the block never runs. The same goes for anything else the
    /// expression only conditionally or repeatedly evaluates.
    #[allow(unused)]
    pub fn lift_temporaries(&mut self, context: &mut AnalysisContext<'_>) -> Vec<Local> {
        let mut locals = match &mut self.kind {
            ExpressionKind::Array(expression) => expression.lift_temporaries(context),
            ExpressionKind::Assign(expression) => expression.lift_temporaries(context),
            ExpressionKind::Break(expression) => expression.lift_temporaries(context),
            ExpressionKind::Call(expression) => expression.lift_temporaries(context),
            ExpressionKind::Cast(expression) => expression.lift_temporaries(context),
            ExpressionKind::FieldAccess(expression) => expression.lift_temporaries(context),
            ExpressionKind::ForLoop(expression) => expression.lift_temporaries(context),
            ExpressionKind::Group(expression) => expression.lift_temporaries(context),
            ExpressionKind::Parenthesized(expression) => expression.lift_temporaries(context),
            ExpressionKind::If(expression) => expression.lift_temporaries(context),
            ExpressionKind::Macro(expression) => expression.lift_temporaries(context),
            ExpressionKind::Match(expression) => expression.lift_temporaries(context),
            ExpressionKind::Range(expression) => expression.lift_temporaries(context),
            ExpressionKind::Reference(expression) => expression.lift_temporaries(context),
            ExpressionKind::Return(expression) => expression.lift_temporaries(context),
            ExpressionKind::StructOrVariant(expression) => expression.lift_temporaries(context),
            ExpressionKind::Tuple(expression) => expression.lift_temporaries(context),
            ExpressionKind::Binary(expression) => expression.lift_temporaries(context),
            ExpressionKind::Unary(expression) => expression.lift_temporaries(context),
            ExpressionKind::Index(expression) => expression.lift_temporaries(context),
            ExpressionKind::MethodCall(expression) => expression.lift_temporaries(context),

            // Everything these evaluate is inside a block, so their temporaries are
            // created when that block is processed. A `while` condition is re-checked
            // before every iteration, which makes it part of the loop just as much.
            ExpressionKind::Block(_) | ExpressionKind::Loop(_) | ExpressionKind::WhileLoop(_) => {
                Vec::new()
            }

            // No sub-expressions to lift.
            ExpressionKind::Continue(_)
            | ExpressionKind::Literal(_)
            | ExpressionKind::FunctionPointer(_)
            | ExpressionKind::LocalBindingValue(_)
            | ExpressionKind::UnitStructOrVariantValue(_)
            | ExpressionKind::Const(_) => Vec::new(),
        };

        if !self.kind.is_place() {
            let ident =
                context.create_temporary(self.syn_repr.span().into_owned(), self.type_.clone());
            let replacement = Expression::new_local_value(
                ident.clone(),
                self.type_.clone(),
                self.syn_repr.clone(),
            );
            let original_expr = mem::replace(self, replacement);
            locals.push(Local::new_temporary(ident.clone(), original_expr));
        }
        locals
    }
}

impl ExpressionKind {
    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(match self {
            ExpressionKind::Array(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Assign(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Block(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Break(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Call(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Cast(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Continue(e) => ExpressionKind::Continue(e.clone()),
            ExpressionKind::FieldAccess(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::ForLoop(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Group(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Parenthesized(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Loop(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::If(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Literal(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Macro(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Match(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::FunctionPointer(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::LocalBindingValue(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::UnitStructOrVariantValue(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Const(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Range(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Reference(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Return(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::StructOrVariant(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Tuple(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::WhileLoop(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Binary(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Unary(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::Index(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            ExpressionKind::MethodCall(e) => e
                .substitute_params(context, span, mapping, error_level)?
                .into(),
        })
    }

    /// Returns `true` if the expression designates memory that a binding already owns:
    /// a local, or a chain of projections rooted at one. Such an expression is not a
    /// temporary — extracting it would copy the value out of its home, which quietly
    /// breaks assignment targets and `&mut` borrows.
    #[must_use]
    fn is_place(&self) -> bool {
        match self {
            ExpressionKind::LocalBindingValue(_) => true,
            ExpressionKind::FieldAccess(expression) => expression.base.kind.is_place(),
            ExpressionKind::Index(expression) => expression.base.kind.is_place(),
            // Whatever produced the pointer, the pointee is owned somewhere else.
            ExpressionKind::Unary(expression) => {
                matches!(expression.syn_repr.op(), syn::UnOp::Deref(_))
            }
            ExpressionKind::Group(expression) => expression.inner.kind.is_place(),
            ExpressionKind::Parenthesized(expression) => expression.inner.kind.is_place(),
            _ => false,
        }
    }
}
