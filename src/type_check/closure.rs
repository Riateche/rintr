use {
    super::{block, expression::ExpressionKind, local::LocalInitValue, statement::Statement},
    crate::{
        definitions::Knowns,
        packages::Definitions,
        type_check::{LocalId, block::Block, expression::Expression},
    },
    indexmap::{IndexMap, map::Entry},
    std::cmp::max,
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
