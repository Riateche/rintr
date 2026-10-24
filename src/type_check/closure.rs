use {
    super::{block, expression::ExpressionKind, local::LocalInitValue, statement::Statement},
    crate::{
        Context, ErrorLevel, Result, ScopePath, bail,
        definitions::{
            FieldDefinition, FunctionDefinition, Knowns, ParamMapping, StructDefinition,
        },
        ensure,
        packages::Definitions,
        type_::{ClosureType, Type},
        type_check::{
            BlockOrExpression, CastAction, FunctionBody, LocalId,
            block::Block,
            context::AnalysisContext,
            expression::{
                CallExpression, CastExpression, ClosureExpression, Expression,
                FieldAccessExpression, FieldAccessKind, FieldValue, FunctionPointerExpression,
                LocalBindingValueExpression, StructOrVariantExpression, UnaryExpression,
            },
            local::Local,
            pattern::PatternKind,
            resolver::create_self_local,
            visit::{Node, NodeMut, visit, visit_mut},
        },
    },
    indexmap::{IndexMap, map::Entry},
    itertools::Itertools,
    std::{cmp::max, iter::once, mem},
    syn::{Ident, Token},
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClosureKind {
    Fn,
    FnMut,
    FnOnce,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CaptureMode {
    Ref,
    RefMut,
    Move,
    // `UniqueImmBorrow` is not supported yet.
}

#[derive(Debug, Clone)]
pub struct ResolvedClosure {
    pub struct_definition: StructDefinition,
    pub kind: ClosureKind,
    pub fn_: Option<FunctionDefinition>,
    pub fn_mut: Option<FunctionDefinition>,
    pub fn_once: FunctionDefinition,
}

fn collect_closure_locals(closure: &ClosureExpression) -> Result<IndexMap<LocalId, Type>> {
    let mut closure_locals = IndexMap::new();

    let mut collect_closure_locals = |node: Node<'_>| {
        if let Node::Pattern(pattern) = node
            && let PatternKind::NewBinding(binding) = pattern.kind()
        {
            closure_locals.insert(binding.local_id().clone(), pattern.type_.clone());
        }
        Ok(())
    };
    for argument in &closure.arguments {
        visit(Node::Pattern(argument), &mut collect_closure_locals)?;
    }
    visit(Node::Expression(&closure.body), &mut collect_closure_locals)?;
    Ok(closure_locals)
}

type CapturesMap = IndexMap<LocalId, (CaptureMode, FieldDefinition)>;

fn collect_closure_captures(
    context: &mut AnalysisContext<'_>,
    closure: &ClosureExpression,
    closure_locals: &IndexMap<LocalId, Type>,
) -> Result<(CapturesMap, ClosureKind)> {
    let mut captures = IndexMap::new();
    let mut max_required_capture_mode = CaptureMode::Ref;
    for (local_id, required_capture_mode) in
        expr_captures(&closure.body, context.definitions, context.knowns).into_items()
    {
        if closure_locals.contains_key(&local_id) {
            continue;
        }
        max_required_capture_mode = max(max_required_capture_mode, required_capture_mode);
        let index = captures.len();
        let final_capture_mode = if closure.move_.is_some() {
            CaptureMode::Move
        } else {
            required_capture_mode
        };
        let local_type = context
            .locals
            .get(&local_id)
            .context(ErrorLevel::Detailed, "unknown local")?;
        let captured_type = match final_capture_mode {
            CaptureMode::Ref => Type::new_ref(local_type.clone()),
            CaptureMode::RefMut => Type::new_ref_mut(local_type.clone()),
            CaptureMode::Move => local_type.clone(),
        };
        let field = FieldDefinition::new(
            Some(local_id.ident().clone()),
            captured_type,
            index,
            local_id.ident().span().clone(),
        );
        captures.insert(local_id, (final_capture_mode, field));
    }

    ensure!(
        captures.keys().map(|local| local.ident()).all_unique(),
        ErrorLevel::Detailed,
        "expected all capture names to be unique"
    );

    let closure_kind = match max_required_capture_mode {
        CaptureMode::Ref => ClosureKind::Fn,
        CaptureMode::RefMut => ClosureKind::FnMut,
        CaptureMode::Move => ClosureKind::FnOnce,
    };
    Ok((captures, closure_kind))
}

fn desugar_capture_usage(
    expr: &mut Expression,
    captures: &CapturesMap,
    closure_type: &ClosureType,
    closure_kind: ClosureKind,
    struct_definition: &StructDefinition,
    self_local_id: &LocalId,
    self_arg_type: &Type,
) -> Result<()> {
    let ExpressionKind::LocalBindingValue(kind) = &mut expr.kind else {
        return Ok(());
    };
    let Some((mode, field)) = captures.get(&kind.local_id) else {
        return Ok(());
    };
    let self_value_expr = Expression {
        kind: LocalBindingValueExpression {
            local_id: self_local_id.clone(),
            span: expr.span.clone(),
        }
        .into(),
        type_: closure_type.clone().into(),
        span: expr.span.clone(),
    };
    let field_access = ExpressionKind::FieldAccess(FieldAccessExpression {
        kind: Some(FieldAccessKind::Struct(struct_definition.clone())),
        base: Box::new(match closure_kind {
            ClosureKind::Fn | ClosureKind::FnMut => Expression {
                kind: UnaryExpression {
                    base: Box::new(self_value_expr),
                    is_mutable_place: false,
                    op: syn::UnOp::Deref(Token![*](expr.span.clone())),
                    span: expr.span.clone(),
                }
                .into(),
                type_: self_arg_type.clone(),
                span: expr.span.clone(),
            },
            ClosureKind::FnOnce => self_value_expr,
        }),
        is_mutable_place: false,
        member: syn::Member::Named(kind.local_id.ident().clone()),
        base_span: expr.span.clone(),
        span: expr.span.clone(),
    });
    match mode {
        CaptureMode::Ref | CaptureMode::RefMut => {
            expr.kind = UnaryExpression {
                base: Box::new(Expression {
                    kind: field_access,
                    type_: field.type_().clone(),
                    span: expr.span.clone(),
                }),
                is_mutable_place: false,
                op: syn::UnOp::Deref(Token![*](expr.span.clone())),
                span: expr.span.clone(),
            }
            .into()
        }
        CaptureMode::Move => {
            expr.kind = field_access;
        }
    }

    Ok(())
}

fn desugar_closure(context: &mut AnalysisContext<'_>, expr: &mut Expression) -> Result<()> {
    let ExpressionKind::Closure(closure) = &mut expr.kind else {
        return Ok(());
    };
    if closure.arguments.iter().any(|arg| arg.type_.has_unknowns())
        || closure.body.type_.has_unknowns()
    {
        return Ok(());
    }

    let old_ensure_full_resolution = context.ensure_full_resolution;
    context.ensure_full_resolution = true;
    let body_result = closure.body.resolve(context);
    context.ensure_full_resolution = old_ensure_full_resolution;
    if body_result.is_err() {
        return Ok(());
    }

    // Desugar nested closures first.
    desugar_closures_in_expr(context, &mut closure.body)?;

    // Collect all locals of the closure.
    let closure_locals_without_self_arg = collect_closure_locals(closure)?;

    // Collect the captures (all locals that are not in the closure's locals)
    // and determine their capture mode and the overall required capture mode.
    let (captures, closure_kind) =
        collect_closure_captures(context, closure, &closure_locals_without_self_arg)?;
    if captures
        .values()
        .any(|(_, field)| field.type_().has_unknowns())
    {
        return Ok(());
    }

    // Create locals for accessing the closure's arguments, just like we do for regular functions.
    let self_ident = Ident::new("self", closure.spans.or1_token.span.clone());
    let self_local_id = LocalId::new(self_ident.clone());
    let closure_type = ClosureType::new(closure.scope_path.clone());
    let self_arg_type = self_arg_type(&closure_type, closure_kind);
    let mut closure_locals = closure_locals_without_self_arg.clone();
    closure_locals.insert(self_local_id.clone(), self_arg_type.clone());
    let self_local = create_self_local(
        context.definitions,
        self_ident,
        self_local_id.clone(),
        self_arg_type.clone(),
        closure.spans.or1_token.span.clone(),
    );

    let mut arg_locals = Vec::new();

    for (pos, argument) in closure.arguments.iter().enumerate() {
        let local = Local {
            pattern: argument.clone(),
            type_ascription: Some(argument.type_.clone()),
            // Adjust index for `self` argument.
            init_value: Some(LocalInitValue::Argument(pos + 1)),
            diverge: None,
            span: argument.syn_repr.span().into_owned(),
        };
        arg_locals.push(local);
    }

    // Create and register `StructDefinition` that determines byte representation of the closure
    // and enables field access.
    let struct_definition = StructDefinition::new_closure(
        closure.scope_path.clone(),
        captures
            .iter()
            .map(|(local, (_mode, field))| (local.ident().clone(), field.clone()))
            .collect(),
    );

    // Replace usage of captures with `self.<capture_name>`.
    visit_mut(NodeMut::Expression(&mut closure.body), &mut |node| {
        if let NodeMut::Expression(expr) = node {
            desugar_capture_usage(
                expr,
                &captures,
                &closure_type,
                closure_kind,
                &struct_definition,
                &self_local_id,
                &self_arg_type,
            )?;
        }
        Ok(())
    })?;

    let closure_return_type = closure.body.type_.clone();
    // Create `FunctionDefinition` for calling the closure.
    let fn_definition = FunctionDefinition::new_closure(
        &closure_type,
        closure_kind,
        &closure.spans,
        closure
            .arguments
            .iter()
            .map(|arg| arg.type_.clone())
            .collect_vec(),
        closure_return_type.clone(),
        context.definitions,
    )?;

    // Construct desugared closure body.
    let body = FunctionBody::new(
        closure_locals,
        closure.body.type_.clone(),
        Block {
            close_brace: closure.body.span.clone(),
            statements: once(self_local)
                .chain(arg_locals.iter().cloned())
                .map(Box::new)
                .map(Statement::Local)
                .chain(once(Statement::Expr(
                    Box::new((*closure.body).clone()),
                    None,
                )))
                .collect(),
        },
        context.knowns.clone(),
        closure.spans.clone().into(),
    );
    context
        .definitions
        .package_caches(closure.scope_path.package_id())?
        .function_bodies
        .insert(fn_definition.fn_scope_path().clone(), body)?;

    // Construct redirect impls.
    let fn_;
    let fn_mut;
    let fn_once;
    match closure_kind {
        ClosureKind::Fn => {
            fn_once = create_closure_redirect_fn(
                closure,
                closure_kind,
                &fn_definition,
                ClosureKind::FnOnce,
                &arg_locals,
                context,
            )?;
            fn_mut = Some(create_closure_redirect_fn(
                closure,
                closure_kind,
                &fn_definition,
                ClosureKind::FnMut,
                &arg_locals,
                context,
            )?);
            fn_ = Some(fn_definition);
        }
        ClosureKind::FnMut => {
            fn_once = create_closure_redirect_fn(
                closure,
                closure_kind,
                &fn_definition,
                ClosureKind::FnOnce,
                &arg_locals,
                context,
            )?;
            fn_mut = Some(fn_definition);
            fn_ = None;
        }
        ClosureKind::FnOnce => {
            fn_once = fn_definition;
            fn_mut = None;
            fn_ = None;
        }
    }
    let resolved = ResolvedClosure {
        struct_definition,
        kind: closure_kind,
        fn_,
        fn_mut,
        fn_once,
    };
    let old = context
        .definitions
        .package_caches(closure.scope_path.package_id())?
        .resolved_closures
        .lock()
        .insert(closure_type.clone(), resolved.clone());
    ensure!(
        old.is_none(),
        ErrorLevel::Detailed,
        "duplicate closure struct"
    );

    // Replace closure expression with struct constructor that stores captures in the closure struct.
    let constructor_fields = captures
        .iter()
        .map(|(local_id, (mode, _field))| {
            let local_value = Expression {
                kind: LocalBindingValueExpression {
                    local_id: local_id.clone(),
                    span: expr.span.clone(),
                }
                .into(),
                type_: context.local_type(local_id)?,
                span: expr.span.clone(),
            };
            let field_value = match mode {
                CaptureMode::Ref => Expression::new_reference(local_value, false),
                CaptureMode::RefMut => Expression::new_reference(local_value, true),
                CaptureMode::Move => local_value,
            };
            Ok(FieldValue {
                value: Box::new(field_value),
                member: syn::Member::Named(local_id.ident().clone()),
                span: expr.span.clone(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    *context.had_progress = true;
    expr.kind = ExpressionKind::StructOrVariant(StructOrVariantExpression {
        definition: resolved.struct_definition.clone().into(),
        fields: constructor_fields,
        rest: None,
        path_span: closure.spans.or1_token.span.clone(),
        span: closure.spans.full.clone(),
    });
    expr.type_ = resolved.struct_definition.as_type().into();
    let mapping = ParamMapping::from_type_pair(
        closure_type.into(),
        resolved.struct_definition.as_type().into(),
    );
    *context.current_type_substitutions = context
        .current_type_substitutions
        .substitute_params(context.substitution(&mapping))?;
    *context.new_type_substitutions = context
        .new_type_substitutions
        .substitute_params(context.substitution(&mapping))?;
    context.new_type_substitutions.add_from(mapping);

    Ok(())
}

fn self_arg_type(closure_type: &ClosureType, closure_kind: ClosureKind) -> Type {
    let closure_type = Type::from(closure_type.clone());
    match closure_kind {
        ClosureKind::Fn => Type::new_ref(closure_type),
        ClosureKind::FnMut => Type::new_ref_mut(closure_type),
        ClosureKind::FnOnce => closure_type,
    }
}

fn create_closure_redirect_fn(
    closure: &ClosureExpression,
    real_closure_kind: ClosureKind,
    real_fn_definition: &FunctionDefinition,
    redirect_from_kind: ClosureKind,
    arg_locals: &[Local],
    context: &mut AnalysisContext<'_>,
) -> Result<FunctionDefinition> {
    let closure_type = ClosureType::new(closure.scope_path.clone());
    let fn_definition = FunctionDefinition::new_closure(
        &closure_type,
        redirect_from_kind,
        &closure.spans,
        closure
            .arguments
            .iter()
            .map(|arg| arg.type_.clone())
            .collect_vec(),
        closure.body.type_.clone(),
        context.definitions,
    )?;

    let self_ident = Ident::new("self", closure.spans.or1_token.span.clone());
    let self_local_id = LocalId::new(self_ident.clone());
    let closure_type = ClosureType::new(closure.scope_path.clone());
    let self_arg_type = self_arg_type(&closure_type, redirect_from_kind);
    let self_local = create_self_local(
        context.definitions,
        self_ident,
        self_local_id.clone(),
        self_arg_type.clone(),
        closure.spans.or1_token.span.clone(),
    );
    let mut closure_locals = IndexMap::new();
    closure_locals.insert(self_local_id.clone(), self_arg_type.clone());

    let self_value_expr = Expression {
        kind: LocalBindingValueExpression {
            local_id: self_local_id.clone(),
            span: closure.spans.or1_token.span.clone(),
        }
        .into(),
        type_: closure_type.clone().into(),
        span: closure.spans.or1_token.span.clone(),
    };
    let new_self_arg = match (redirect_from_kind, real_closure_kind) {
        (ClosureKind::FnMut, ClosureKind::Fn) => {
            let new_self_arg_type = Type::new_ref(
                self_arg_type
                    .as_ref()
                    .context(ErrorLevel::Detailed, "expected ref in self arg type")?
                    .target()
                    .clone(),
            );
            Expression {
                kind: ExpressionKind::Cast(CastExpression {
                    base: Box::new(self_value_expr),
                    destination_type: new_self_arg_type.clone(),
                    action: Some(CastAction::Bits),
                    destination_type_span: closure.spans.or1_token.span.clone(),
                    as_span: closure.spans.or1_token.span.clone(),
                    span: closure.spans.or1_token.span.clone(),
                }),
                type_: new_self_arg_type,
                span: closure.spans.or1_token.span.clone(),
            }
        }
        (ClosureKind::FnOnce, ClosureKind::Fn) => Expression::new_reference(self_value_expr, false),
        (ClosureKind::FnOnce, ClosureKind::FnMut) => {
            Expression::new_reference(self_value_expr, true)
        }
        _ => bail!(
            ErrorLevel::Detailed,
            "invalid closure redirect from {redirect_from_kind:?} to {real_closure_kind:?}"
        ),
    };
    let mut call_args = vec![new_self_arg];

    for arg in &closure.arguments {
        visit(Node::Pattern(arg), &mut |node| {
            if let Node::Pattern(pattern) = node
                && let PatternKind::NewBinding(kind) = pattern.kind()
            {
                closure_locals.insert(kind.local_id().clone(), pattern.type_.clone());
                call_args.push(Expression {
                    kind: ExpressionKind::LocalBindingValue(LocalBindingValueExpression {
                        local_id: kind.local_id().clone(),
                        span: pattern.syn_repr.span().clone().into_owned(),
                    }),
                    type_: pattern.type_.clone(),
                    span: pattern.syn_repr.span().clone().into_owned(),
                });
            }

            Ok(())
        })?;
    }

    let redirect_call = Expression {
        kind: ExpressionKind::Call(CallExpression {
            callable: Box::new(Expression {
                kind: ExpressionKind::FunctionPointer(FunctionPointerExpression {
                    definition: real_fn_definition.clone(),
                    method: None,
                    span: closure.spans.or1_token.span.clone(),
                }),
                type_: real_fn_definition.fn_type().clone().into(),
                span: closure.spans.or1_token.span.clone(),
            }),
            arguments: call_args,
            operation_span: closure.spans.or1_token.span.clone(),
            is_method_call: false,
            span: closure.spans.or1_token.span.clone(),
        }),
        type_: closure.body.type_.clone(),
        span: closure.spans.or1_token.span.clone(),
    };

    let body = FunctionBody::new(
        closure_locals,
        closure.body.type_.clone(),
        Block {
            close_brace: closure.body.span.clone(),
            statements: once(self_local)
                .chain(arg_locals.iter().cloned())
                .map(Box::new)
                .map(Statement::Local)
                .chain(once(Statement::Expr(Box::new(redirect_call), None)))
                .collect(),
        },
        context.knowns.clone(),
        closure.spans.clone().into(),
    );
    context
        .definitions
        .package_caches(closure.scope_path.package_id())?
        .function_bodies
        .insert(fn_definition.fn_scope_path().clone(), body)?;

    Ok(fn_definition)
}

pub fn desugar_closures(
    context: &mut AnalysisContext<'_>,
    block_or_expr: &mut BlockOrExpression,
) -> Result<()> {
    desugar_closure_exprs(context, block_or_expr.node_mut())?;
    promote_closure_calls(context, block_or_expr.node_mut())
}

/// Both passes over a single expression, used for a closure's body before it is moved out of
/// the tree. See the call site in [`desugar_closure`].
fn desugar_closures_in_expr(
    context: &mut AnalysisContext<'_>,
    expr: &mut Expression,
) -> Result<()> {
    desugar_closure_exprs(context, NodeMut::Expression(expr))?;
    promote_closure_calls(context, NodeMut::Expression(expr))
}

/// Replace every closure expression with the constructor of its capture struct.
fn desugar_closure_exprs(context: &mut AnalysisContext<'_>, node: NodeMut<'_>) -> Result<()> {
    visit_mut(node, &mut |node| {
        if let NodeMut::Expression(expr) = node {
            desugar_closure(context, expr)
        } else {
            Ok(())
        }
    })
}

/// Replace closure callables with function pointer callables.
fn promote_closure_calls(context: &mut AnalysisContext<'_>, node: NodeMut<'_>) -> Result<()> {
    visit_mut(node, &mut |node| {
        let NodeMut::Expression(expr) = node else {
            return Ok(());
        };
        let ExpressionKind::Call(call) = &mut expr.kind else {
            return Ok(());
        };
        let callable_type = substituted_type(context, &call.callable.type_)?;
        let Some(closure_scope_path) = closure_scope_path(&callable_type) else {
            return Ok(());
        };
        let resolved = context
            .definitions
            .package_caches(closure_scope_path.package_id())?
            .resolved_closures
            .lock()
            .get(&ClosureType::new(closure_scope_path.clone()))
            .cloned()
            .context(ErrorLevel::Detailed, "missing closure fn")?;
        let main_closure_fn = match resolved.kind {
            ClosureKind::Fn => resolved
                .fn_
                .clone()
                .context(ErrorLevel::Detailed, "missing main closure fn")?,
            ClosureKind::FnMut => resolved
                .fn_mut
                .clone()
                .context(ErrorLevel::Detailed, "missing main closure fn")?,
            ClosureKind::FnOnce => resolved.fn_once.clone(),
        };
        let new_callable = Expression {
            type_: main_closure_fn.fn_type().clone().into(),
            kind: FunctionPointerExpression::new(main_closure_fn, &call.callable.span).into(),
            span: call.callable.span.clone(),
        };

        let mut old_callable = mem::replace(&mut *call.callable, new_callable);
        // The synthesized fn takes the closure in its pre-desugar form, and the receiver can
        // end up inside a body that is about to be cached -- where no later substitution will
        // reconcile the two -- so name that form rather than whatever the callable held.
        old_callable.type_ = ClosureType::new(closure_scope_path.clone()).into();
        let receiver_arg = match resolved.kind {
            ClosureKind::Fn => Expression::new_reference(old_callable, false),
            ClosureKind::FnMut => Expression::new_reference(old_callable, true),
            ClosureKind::FnOnce => old_callable,
        };
        call.arguments.insert(0, receiver_arg);
        Ok(())
    })
}

/// The scope path of the closure `type_` denotes, in either of the two forms a closure type
/// takes: [`Type::Closure`] before desugaring and the capture struct after it.
fn closure_scope_path(type_: &Type) -> Option<&ScopePath> {
    match type_ {
        Type::Closure(closure_type) => Some(closure_type.closure_scope_path()),
        Type::Struct(struct_type) if struct_type.is_closure() => {
            Some(struct_type.struct_scope_path())
        }
        _ => None,
    }
}

/// The type `type_` will hold once this iteration's substitutions are applied.
///
/// An expression's `type_` lags the inference state: a callable reading a local still carries
/// the inference variable the closure type was equalized with, because the local itself only
/// catches up at the start of the next iteration. Matching on the field as written would
/// therefore miss every closure desugared during this iteration.
fn substituted_type(context: &AnalysisContext<'_>, type_: &Type) -> Result<Type> {
    let type_ =
        type_.substitute_params(context.substitution(context.current_type_substitutions))?;
    type_.substitute_params(context.substitution(context.new_type_substitutions))
}

#[derive(Debug, Default)]
pub struct Captures {
    // For now, we only support capturing whole locals, not projections.
    items: IndexMap<LocalId, CaptureMode>,
}

impl Captures {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, local_id: LocalId, mode: CaptureMode) {
        match self.items.entry(local_id) {
            Entry::Occupied(mut entry) => {
                let value = entry.get_mut();
                *value = max(*value, mode);
            }
            Entry::Vacant(entry) => {
                entry.insert(mode);
            }
        }
    }

    pub fn extend(&mut self, other: Captures) {
        for (local_id, mode) in other.items {
            self.add(local_id, mode);
        }
    }

    #[allow(dead_code)]
    pub fn items(&self) -> &IndexMap<LocalId, CaptureMode> {
        &self.items
    }

    pub fn into_items(self) -> IndexMap<LocalId, CaptureMode> {
        self.items
    }
}

// NOTE: for now, we don't track projections, so place is just a local.
pub fn expr_to_place(expr: &Expression) -> Option<LocalId> {
    match &expr.kind {
        ExpressionKind::Block(expr) => block_to_place(&expr.block),
        ExpressionKind::FieldAccess(expr) => expr_to_place(&expr.base),
        ExpressionKind::Group(expr) => expr_to_place(&expr.inner),
        ExpressionKind::Parenthesized(expr) => expr_to_place(&expr.inner),
        ExpressionKind::LocalBindingValue(expr) => Some(expr.local_id.clone()),
        ExpressionKind::Unary(expr) => {
            if matches!(&expr.op, syn::UnOp::Deref(_)) {
                expr_to_place(&expr.base)
            } else {
                None
            }
        }
        _ => None,
    }
}

pub fn block_to_place(block: &Block) -> Option<LocalId> {
    match block.returned_value() {
        block::ReturnedValue::Unit | block::ReturnedValue::Diverging(_) => None,
        block::ReturnedValue::Expr { expr, .. } => expr_to_place(expr),
    }
}

pub fn expr_captures(expr: &Expression, definitions: Definitions<'_>, knowns: &Knowns) -> Captures {
    let d = definitions;
    let k = knowns;
    let mut captures = Captures::new();
    match &expr.kind {
        ExpressionKind::Array(expr) => {
            for expr in &expr.elements {
                captures.extend(expr_captures(expr, d, k));
            }
        }
        ExpressionKind::Assign(expr) => {
            if let Some(place) = expr_to_place(&expr.left) {
                captures.add(place, CaptureMode::RefMut);
            }
            captures.extend(expr_captures(&expr.right, d, k));
        }
        ExpressionKind::Block(expr) => captures.extend(block_captures(&expr.block, d, k)),
        ExpressionKind::Break(expr) => {
            if let Some(expr) = &expr.value {
                captures.extend(expr_captures(expr, d, k));
            }
        }
        ExpressionKind::Call(expr) => {
            captures.extend(expr_captures(&expr.callable, d, k));
            for expr in &expr.arguments {
                captures.extend(expr_captures(expr, d, k));
            }
        }
        ExpressionKind::Cast(expr) => {
            captures.extend(expr_captures(&expr.base, d, k));
        }
        ExpressionKind::Closure(expr) => captures.extend(expr_captures(&expr.body, d, k)),
        ExpressionKind::Continue(_) => {}
        ExpressionKind::FieldAccess(field_access) => {
            if let Some(place) = expr_to_place(&field_access.base) {
                let mode = if definitions.is_copy(&expr.type_, knowns) {
                    CaptureMode::Ref
                } else {
                    CaptureMode::Move
                };
                captures.add(place, mode);
            } else {
                captures.extend(expr_captures(&field_access.base, d, k));
            }
        }
        ExpressionKind::ForLoop(expr) => {
            captures.extend(expr_captures(&expr.iterator, d, k));
            captures.extend(block_captures(&expr.body, d, k));
        }
        ExpressionKind::Group(expr) => captures.extend(expr_captures(&expr.inner, d, k)),
        ExpressionKind::Parenthesized(expr) => captures.extend(expr_captures(&expr.inner, d, k)),
        ExpressionKind::Loop(expr) => captures.extend(block_captures(&expr.body, d, k)),
        ExpressionKind::If(expr) => {
            captures.extend(expr_captures(&expr.condition, d, k));
            captures.extend(block_captures(&expr.then, d, k));
            if let Some(expr) = &expr.else_ {
                captures.extend(expr_captures(expr, d, k));
            }
        }
        ExpressionKind::IfLet(expr) => {
            captures.extend(expr_captures(&expr.scrutinee, d, k));
            captures.extend(block_captures(&expr.then, d, k));
            if let Some(expr) = &expr.else_ {
                captures.extend(expr_captures(expr, d, k));
            }
        }
        ExpressionKind::Literal(_) => {}
        ExpressionKind::Macro(expr) => {
            for expr in &expr.arguments {
                captures.extend(expr_captures(expr, d, k));
            }
        }
        ExpressionKind::Match(expr) => {
            captures.extend(expr_captures(&expr.base, d, k));
            for arm in &expr.arms {
                if let Some(expr) = &arm.guard {
                    captures.extend(expr_captures(expr, d, k));
                }
                captures.extend(expr_captures(&arm.body, d, k))
            }
        }
        ExpressionKind::FunctionPointer(_) => {}
        ExpressionKind::LocalBindingValue(local) => {
            let mode = if definitions.is_copy(&expr.type_, knowns) {
                CaptureMode::Ref
            } else {
                CaptureMode::Move
            };
            captures.add(local.local_id.clone(), mode);
        }
        ExpressionKind::UnitStructOrVariantValue(_) => {}
        ExpressionKind::Const(_) => {}
        ExpressionKind::ConstParameter(_) => {}
        ExpressionKind::Range(expr) => {
            if let Some(expr) = &expr.start {
                captures.extend(expr_captures(expr, d, k));
            }
            if let Some(expr) = &expr.end {
                captures.extend(expr_captures(expr, d, k));
            }
        }
        ExpressionKind::Repeat(expr) => captures.extend(expr_captures(&expr.value, d, k)),
        ExpressionKind::Reference(expr) => {
            if let Some(place) = expr_to_place(&expr.base) {
                captures.add(
                    place,
                    if expr.is_mutable {
                        CaptureMode::RefMut
                    } else {
                        CaptureMode::Ref
                    },
                );
            } else {
                captures.extend(expr_captures(&expr.base, d, k));
            }
        }
        ExpressionKind::Return(expr) => {
            if let Some(expr) = &expr.value {
                captures.extend(expr_captures(expr, d, k));
            }
        }
        ExpressionKind::StructOrVariant(expr) => {
            for field in &expr.fields {
                captures.extend(expr_captures(&field.value, d, k));
            }
        }
        ExpressionKind::Tuple(expr) => {
            for expr in &expr.fields {
                captures.extend(expr_captures(expr, d, k));
            }
        }
        ExpressionKind::WhileLoop(expr) => {
            captures.extend(expr_captures(&expr.condition, d, k));
            captures.extend(block_captures(&expr.body, d, k));
        }
        ExpressionKind::Binary(expr) => {
            captures.extend(expr_captures(&expr.left, d, k));
            captures.extend(expr_captures(&expr.right, d, k));
        }
        ExpressionKind::Unary(expr) => {
            if let Some(place) = expr_to_place(&expr.base) {
                captures.add(place.clone(), CaptureMode::Move);
            } else {
                captures.extend(expr_captures(&expr.base, d, k));
            }
        }
        ExpressionKind::Unsize(expr) => captures.extend(expr_captures(&expr.base, d, k)),
        ExpressionKind::Index(expr) => {
            captures.extend(expr_captures(&expr.base, d, k));
            captures.extend(expr_captures(&expr.index, d, k));
        }
        ExpressionKind::MethodCall(expr) => {
            captures.extend(expr_captures(&expr.receiver, d, k));
            for expr in &expr.arguments {
                captures.extend(expr_captures(expr, d, k));
            }
        }
    }
    captures
}

pub fn block_captures(block: &Block, definitions: Definitions<'_>, knowns: &Knowns) -> Captures {
    let mut captures = Captures::new();
    for statement in &block.statements {
        match statement {
            Statement::Local(local) => {
                if let Some(init_value) = &local.init_value {
                    match init_value {
                        LocalInitValue::Expression(expr) => {
                            captures.extend(expr_captures(expr, definitions, knowns))
                        }
                        LocalInitValue::Argument(_) => {}
                    }
                }
            }
            Statement::Expr(expr, _semi) => {
                captures.extend(expr_captures(expr, definitions, knowns));
            }
        }
    }
    captures
}
