use {
    super::{block, expression::ExpressionKind, local::LocalInitValue, statement::Statement},
    crate::{
        Context, ErrorLevel, Result, ScopePath,
        definitions::{FieldDefinition, FunctionDefinition, Knowns, StructDefinition},
        ensure,
        packages::Definitions,
        type_::{ClosureType, Type},
        type_check::{
            BlockOrExpression, FunctionBody, LocalId,
            block::Block,
            context::AnalysisContext,
            expression::{
                ClosureExpression, Expression, FieldAccessExpression, FieldAccessKind, FieldValue,
                FunctionPointerExpression, LocalBindingValueExpression, StructOrVariantExpression,
                UnaryExpression,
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

pub struct ClosureImpls {
    pub closure_scope_path: ScopePath,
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

pub fn desugar_closure(
    context: &mut AnalysisContext<'_>,
    expr: &mut Expression,
) -> Result<Option<ClosureImpls>> {
    let ExpressionKind::Closure(closure) = &mut expr.kind else {
        return Ok(None);
    };
    // Collect all locals of the closure.
    let mut closure_locals = collect_closure_locals(closure)?;

    // Collect the captures (all locals that are not in the closure's locals)
    // and determine their capture mode and the overall required capture mode.
    let (captures, closure_kind) = collect_closure_captures(context, closure, &closure_locals)?;

    // Create locals for accessing the closure's arguments, just like we do for regular functions.
    let self_ident = Ident::new("self", closure.spans.or1_token.span.clone());
    let self_local_id = LocalId::new(self_ident.clone());
    let closure_type = ClosureType::new(closure.scope_path.clone());
    let self_arg_type = {
        let closure_type = Type::from(closure_type.clone());
        match closure_kind {
            ClosureKind::Fn => Type::new_ref(closure_type),
            ClosureKind::FnMut => Type::new_ref_mut(closure_type),
            ClosureKind::FnOnce => closure_type,
        }
    };
    closure_locals.insert(self_local_id.clone(), self_arg_type.clone());
    let self_local = create_self_local(
        context.definitions,
        self_ident,
        self_local_id.clone(),
        self_arg_type.clone(),
        closure.spans.or1_token.span.clone(),
    );

    let mut arg_locals = vec![self_local];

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
    let old = context
        .definitions
        .package_caches(closure.scope_path.package_id())?
        .closure_structs
        .lock()
        .insert(closure_type.clone(), struct_definition.clone());
    ensure!(
        old.is_none(),
        ErrorLevel::Detailed,
        "duplicate closure struct"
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

    // Create `FunctionDefinition` for calling the closure.
    let fn_definition = FunctionDefinition::new_closure(
        &closure_type,
        closure_kind,
        &closure.spans,
        closure
            .arguments
            .iter()
            .map(|arg| arg.type_.clone())
            .collect(),
        closure.body.type_.clone(),
        &context.definitions,
    )?;

    // Construct desugared closure body.
    let body = FunctionBody::new(
        closure_locals,
        closure.body.type_.clone(),
        Block {
            close_brace: closure.body.span.clone(),
            statements: arg_locals
                .into_iter()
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

    // Replace closure expression with struct constructor that stores captures in the closure struct.
    let constructor_fields = captures
        .iter()
        .map(|(local_id, (mode, field))| {
            let local_value = Expression {
                kind: LocalBindingValueExpression {
                    local_id: local_id.clone(),
                    span: expr.span.clone(),
                }
                .into(),
                type_: field.type_().clone(),
                span: expr.span.clone(),
            };
            let field_value = match mode {
                CaptureMode::Ref => Expression::new_reference(local_value, false),
                CaptureMode::RefMut => Expression::new_reference(local_value, true),
                CaptureMode::Move => local_value,
            };
            FieldValue {
                value: Box::new(field_value),
                member: syn::Member::Named(local_id.ident().clone()),
                span: expr.span.clone(),
            }
        })
        .collect();
    expr.kind = ExpressionKind::StructOrVariant(StructOrVariantExpression {
        definition: struct_definition.into(),
        fields: constructor_fields,
        rest: None,
        path_span: closure.spans.or1_token.span.clone(),
        span: closure.spans.full.clone(),
    });
    let fn_;
    let fn_mut;
    let fn_once;
    match closure_kind {
        ClosureKind::Fn => {
            fn_once = fn_definition.clone(); // TODO
            fn_mut = Some(fn_definition.clone()); // TODO
            fn_ = Some(fn_definition);
        }
        ClosureKind::FnMut => {
            fn_once = fn_definition.clone(); // TODO
            fn_mut = Some(fn_definition);
            fn_ = None;
        }
        ClosureKind::FnOnce => {
            fn_once = fn_definition;
            fn_mut = None;
            fn_ = None;
        }
    }

    Ok(Some(ClosureImpls {
        closure_scope_path: closure_type.closure_scope_path().clone(),
        kind: closure_kind,
        fn_,
        fn_mut,
        fn_once,
    }))
}

pub fn desugar_closures(
    context: &mut AnalysisContext<'_>,
    block_or_expr: &mut BlockOrExpression,
) -> Result<()> {
    let mut closure_impls = IndexMap::new();

    visit_mut(block_or_expr.node_mut(), &mut |node| {
        let NodeMut::Expression(expr) = node else {
            return Ok(());
        };

        if let Some(impls) = desugar_closure(context, expr)? {
            closure_impls.insert(impls.closure_scope_path.clone(), impls);
        }
        Ok(())
    })?;
    // Replace closure callables with function pointer callables.
    visit_mut(block_or_expr.node_mut(), &mut |node| {
        let NodeMut::Expression(expr) = node else {
            return Ok(());
        };
        let ExpressionKind::Call(call) = &mut expr.kind else {
            return Ok(());
        };
        if let Type::Closure(closure_type) = &mut call.callable.type_ {
            let impls = closure_impls
                .get(closure_type.closure_scope_path())
                .context(ErrorLevel::Detailed, "missing closure fn")?;
            let main_closure_fn = match impls.kind {
                ClosureKind::Fn => impls
                    .fn_
                    .clone()
                    .context(ErrorLevel::Detailed, "missing main closure fn")?,
                ClosureKind::FnMut => impls
                    .fn_mut
                    .clone()
                    .context(ErrorLevel::Detailed, "missing main closure fn")?,
                ClosureKind::FnOnce => impls.fn_once.clone(),
            };
            let new_callable = Expression {
                type_: main_closure_fn.fn_type().clone().into(),
                kind: FunctionPointerExpression::new(main_closure_fn, &call.callable.span).into(),
                span: call.callable.span.clone(),
            };

            let old_callable = mem::replace(&mut *call.callable, new_callable);
            let receiver_arg = match impls.kind {
                ClosureKind::Fn => Expression::new_reference(old_callable, false),
                ClosureKind::FnMut => Expression::new_reference(old_callable, true),
                ClosureKind::FnOnce => old_callable,
            };
            call.arguments.insert(0, receiver_arg);
        }
        Ok(())
    })?;
    Ok(())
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
