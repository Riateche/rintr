use {
    super::{block, expression::ExpressionKind, local::LocalInitValue, statement::Statement},
    crate::type_check::{LocalId, block::Block, expression::Expression},
    indexmap::{IndexMap, map::Entry},
    std::cmp::max,
};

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

pub fn expr_captures(expr: &Expression) -> Captures {
    let mut captures = Captures::new();
    match &expr.kind {
        ExpressionKind::Array(expr) => {
            for expr in &expr.elements {
                captures.extend(expr_captures(expr));
            }
        }
        ExpressionKind::Assign(expr) => {
            if let Some(place) = expr_to_place(&expr.left) {
                captures.add(place, CaptureMode::RefMut);
            }
            captures.extend(expr_captures(&expr.right));
        }
        ExpressionKind::Block(expr) => captures.extend(block_captures(&expr.block)),
        ExpressionKind::Break(expr) => {
            if let Some(expr) = &expr.value {
                captures.extend(expr_captures(expr));
            }
        }
        ExpressionKind::Call(expr) => {
            captures.extend(expr_captures(&expr.callable));
            for expr in &expr.arguments {
                captures.extend(expr_captures(expr));
            }
        }
        ExpressionKind::Cast(expr) => {
            captures.extend(expr_captures(&expr.base));
        }
        ExpressionKind::Closure(expr) => captures.extend(expr_captures(&expr.body)),
        ExpressionKind::Continue(_) => {}
        ExpressionKind::FieldAccess(expr) => {
            if let Some(place) = expr_to_place(&expr.base) {
                captures.add(place, CaptureMode::Move);
            } else {
                captures.extend(expr_captures(&expr.base));
            }
        }
        ExpressionKind::ForLoop(expr) => {
            captures.extend(expr_captures(&expr.iterator));
            captures.extend(block_captures(&expr.body));
        }
        ExpressionKind::Group(expr) => captures.extend(expr_captures(&expr.inner)),
        ExpressionKind::Parenthesized(expr) => captures.extend(expr_captures(&expr.inner)),
        ExpressionKind::Loop(expr) => captures.extend(block_captures(&expr.body)),
        ExpressionKind::If(expr) => {
            captures.extend(expr_captures(&expr.condition));
            captures.extend(block_captures(&expr.then));
            if let Some(expr) = &expr.else_ {
                captures.extend(expr_captures(expr));
            }
        }
        ExpressionKind::IfLet(expr) => {
            captures.extend(expr_captures(&expr.scrutinee));
            captures.extend(block_captures(&expr.then));
            if let Some(expr) = &expr.else_ {
                captures.extend(expr_captures(expr));
            }
        }
        ExpressionKind::Literal(_) => {}
        ExpressionKind::Macro(expr) => {
            for expr in &expr.arguments {
                captures.extend(expr_captures(expr));
            }
        }
        ExpressionKind::Match(expr) => {
            captures.extend(expr_captures(&expr.base));
            for arm in &expr.arms {
                if let Some(expr) = &arm.guard {
                    captures.extend(expr_captures(expr));
                }
                captures.extend(expr_captures(&arm.body))
            }
        }
        ExpressionKind::FunctionPointer(_) => {}
        ExpressionKind::LocalBindingValue(expr) => {
            captures.add(expr.local_id.clone(), CaptureMode::Move);
        }
        ExpressionKind::UnitStructOrVariantValue(_) => {}
        ExpressionKind::Const(_) => {}
        ExpressionKind::ConstParameter(_) => {}
        ExpressionKind::Range(expr) => {
            if let Some(expr) = &expr.start {
                captures.extend(expr_captures(expr));
            }
            if let Some(expr) = &expr.end {
                captures.extend(expr_captures(expr));
            }
        }
        ExpressionKind::Repeat(expr) => captures.extend(expr_captures(&expr.value)),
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
                captures.extend(expr_captures(&expr.base));
            }
        }
        ExpressionKind::Return(expr) => {
            if let Some(expr) = &expr.value {
                captures.extend(expr_captures(expr));
            }
        }
        ExpressionKind::StructOrVariant(expr) => {
            for field in &expr.fields {
                captures.extend(expr_captures(&field.value));
            }
        }
        ExpressionKind::Tuple(expr) => {
            for expr in &expr.fields {
                captures.extend(expr_captures(expr));
            }
        }
        ExpressionKind::WhileLoop(expr) => {
            captures.extend(expr_captures(&expr.condition));
            captures.extend(block_captures(&expr.body));
        }
        ExpressionKind::Binary(expr) => {
            captures.extend(expr_captures(&expr.left));
            captures.extend(expr_captures(&expr.right));
        }
        ExpressionKind::Unary(expr) => {
            if let Some(place) = expr_to_place(&expr.base) {
                captures.add(place.clone(), CaptureMode::Move);
            } else {
                captures.extend(expr_captures(&expr.base));
            }
        }
        ExpressionKind::Unsize(expr) => captures.extend(expr_captures(&expr.base)),
        ExpressionKind::Index(expr) => {
            captures.extend(expr_captures(&expr.base));
            captures.extend(expr_captures(&expr.index));
        }
        ExpressionKind::MethodCall(expr) => {
            captures.extend(expr_captures(&expr.receiver));
            for expr in &expr.arguments {
                captures.extend(expr_captures(expr));
            }
        }
    }
    captures
}

pub fn block_captures(block: &Block) -> Captures {
    let mut captures = Captures::new();
    for statement in &block.statements {
        match statement {
            Statement::Local(local) => {
                if let Some(init_value) = &local.init_value {
                    match init_value {
                        LocalInitValue::Expression(expr) => captures.extend(expr_captures(expr)),
                        LocalInitValue::Argument(_) => {}
                    }
                }
            }
            Statement::Expr(expr, _semi) => {
                captures.extend(expr_captures(expr));
            }
        }
    }
    captures
}
