//! Traversal of an analysed body: one function per direction, both reaching every node.

use crate::{
    error::Result,
    type_check::{
        block::Block,
        expression::{Condition, Expression, ExpressionKind, Subcondition},
        local::{Local, LocalInitValue},
        pattern::{Pattern, PatternKind},
        statement::Statement,
    },
};

/// A node of an analysed body, as [`visit`] hands it to a visitor.
#[derive(Debug, Clone, Copy)]
pub enum Node<'a> {
    Block(&'a Block),
    Local(&'a Local),
    Expression(&'a Expression),
    Pattern(&'a Pattern),
}

/// [`Node`], for a traversal that rewrites what it visits.
#[derive(Debug)]
pub enum NodeMut<'a> {
    Block(&'a mut Block),
    Local(&'a mut Local),
    Expression(&'a mut Expression),
    Pattern(&'a mut Pattern),
}

/// Visit `node` and every node below it, parents before children.
pub fn visit(node: Node<'_>, visitor: &mut impl FnMut(Node<'_>) -> Result<()>) -> Result<()> {
    visitor(node)?;
    visit_direct_children(node, &mut |child| visit(child, visitor))
}

/// Visit the nodes directly below `node`, without descending any further.
pub fn visit_direct_children(
    node: Node<'_>,
    visitor: &mut impl FnMut(Node<'_>) -> Result<()>,
) -> Result<()> {
    match node {
        Node::Block(block) => {
            for statement in &block.statements {
                match statement {
                    Statement::Local(local) => visitor(Node::Local(local))?,
                    Statement::Expr(expression, _semi) => visitor(Node::Expression(expression))?,
                }
            }
        }
        Node::Local(local) => {
            visitor(Node::Pattern(&local.pattern))?;
            match &local.init_value {
                Some(LocalInitValue::Expression(expression)) => {
                    visitor(Node::Expression(expression))?
                }
                // An argument is bound by the caller, so there is no initializer to walk.
                Some(LocalInitValue::Argument(_)) | None => {}
            }
            if let Some(diverge) = &local.diverge {
                visitor(Node::Expression(diverge))?;
            }
        }
        Node::Expression(expression) => match &expression.kind {
            ExpressionKind::Array(e) => {
                for element in &e.elements {
                    visitor(Node::Expression(element))?;
                }
            }
            ExpressionKind::Assign(e) => {
                visitor(Node::Expression(&e.left))?;
                visitor(Node::Expression(&e.right))?;
            }
            ExpressionKind::Binary(e) => {
                visitor(Node::Expression(&e.left))?;
                visitor(Node::Expression(&e.right))?;
            }
            ExpressionKind::Block(e) => visitor(Node::Block(&e.block))?,
            ExpressionKind::Break(e) => {
                if let Some(value) = &e.value {
                    visitor(Node::Expression(value))?;
                }
            }
            ExpressionKind::Call(e) => {
                visitor(Node::Expression(&e.callable))?;
                for argument in &e.arguments {
                    visitor(Node::Expression(argument))?;
                }
            }
            ExpressionKind::Cast(e) => visitor(Node::Expression(&e.base))?,
            ExpressionKind::Closure(e) => {
                for argument in &e.arguments {
                    visitor(Node::Pattern(argument))?;
                }
                visitor(Node::Expression(&e.body))?;
            }
            ExpressionKind::FieldAccess(e) => visitor(Node::Expression(&e.base))?,
            ExpressionKind::ForLoop(e) => {
                visitor(Node::Expression(&e.iterable))?;
                visitor(Node::Expression(&e.into_iter))?;
                visitor(Node::Expression(&e.next))?;
                visitor(Node::Pattern(&e.pattern))?;
                visitor(Node::Block(&e.body))?;
            }
            ExpressionKind::Group(e) => visitor(Node::Expression(&e.inner))?,
            ExpressionKind::If(e) => {
                visit_condition(&e.condition, visitor)?;
                visitor(Node::Block(&e.then))?;
                if let Some(else_) = &e.else_ {
                    visitor(Node::Expression(else_))?;
                }
            }
            ExpressionKind::Index(e) => {
                visitor(Node::Expression(&e.base))?;
                visitor(Node::Expression(&e.index))?;
            }
            ExpressionKind::Loop(e) => visitor(Node::Block(&e.body))?,
            ExpressionKind::Macro(e) => {
                for argument in &e.arguments {
                    visitor(Node::Expression(argument))?;
                }
            }
            ExpressionKind::Match(e) => {
                visitor(Node::Expression(&e.base))?;
                for arm in &e.arms {
                    visitor(Node::Pattern(&arm.pattern))?;
                    if let Some(guard) = &arm.guard {
                        visitor(Node::Expression(guard))?;
                    }
                    visitor(Node::Expression(&arm.body))?;
                }
            }
            ExpressionKind::MethodCall(e) => {
                visitor(Node::Expression(&e.receiver))?;
                for argument in &e.arguments {
                    visitor(Node::Expression(argument))?;
                }
            }
            ExpressionKind::Parenthesized(e) => visitor(Node::Expression(&e.inner))?,
            ExpressionKind::Range(e) => {
                if let Some(start) = &e.start {
                    visitor(Node::Expression(start))?;
                }
                if let Some(end) = &e.end {
                    visitor(Node::Expression(end))?;
                }
            }
            ExpressionKind::Reference(e) => visitor(Node::Expression(&e.base))?,
            ExpressionKind::Repeat(e) => visitor(Node::Expression(&e.value))?,
            ExpressionKind::Return(e) => {
                if let Some(value) = &e.value {
                    visitor(Node::Expression(value))?;
                }
            }
            ExpressionKind::StructOrVariant(e) => {
                for field in &e.fields {
                    visitor(Node::Expression(&field.value))?;
                }
                if let Some(rest) = &e.rest {
                    visitor(Node::Expression(rest))?;
                }
            }
            ExpressionKind::Tuple(e) => {
                for field in &e.fields {
                    visitor(Node::Expression(field))?;
                }
            }
            ExpressionKind::Unary(e) => visitor(Node::Expression(&e.base))?,
            ExpressionKind::Unsize(e) => visitor(Node::Expression(&e.base))?,
            ExpressionKind::WhileLoop(e) => {
                visit_condition(&e.condition, visitor)?;
                visitor(Node::Block(&e.body))?;
            }
            ExpressionKind::Const(_)
            | ExpressionKind::ConstParameter(_)
            | ExpressionKind::Continue(_)
            | ExpressionKind::FunctionPointer(_)
            | ExpressionKind::Literal(_)
            | ExpressionKind::LocalBindingValue(_)
            | ExpressionKind::Static(_)
            | ExpressionKind::UnitStructOrVariantValue(_) => {}
        },
        Node::Pattern(pattern) => match pattern.kind() {
            PatternKind::NewBinding(p) => {
                if let Some(subpattern) = p.subpattern() {
                    visitor(Node::Pattern(subpattern))?;
                }
            }
            PatternKind::Or(p) => {
                for case in &p.cases {
                    visitor(Node::Pattern(case))?;
                }
            }
            PatternKind::Parenthesized(p) => visitor(Node::Pattern(&p.inner))?,
            PatternKind::Range(p) => {
                if let Some(start) = &p.start {
                    visitor(Node::Expression(start))?;
                }
                if let Some(end) = &p.end {
                    visitor(Node::Expression(end))?;
                }
            }
            PatternKind::Reference(p) => visitor(Node::Pattern(&p.inner))?,
            PatternKind::Slice(p) => {
                for element in &p.elements {
                    visitor(Node::Pattern(element))?;
                }
            }
            PatternKind::StructOrVariant(p) => {
                for field in p.fields.fields() {
                    visitor(Node::Pattern(&field.pattern))?;
                }
            }
            PatternKind::Tuple(p) => {
                for field in &p.fields {
                    visitor(Node::Pattern(field))?;
                }
            }
            PatternKind::Const(_)
            | PatternKind::Literal(_)
            | PatternKind::Rest(_)
            | PatternKind::Wild(_) => {}
        },
    }
    Ok(())
}

/// Hand the nodes of a condition to `visitor`, in evaluation order.
fn visit_condition(
    condition: &Condition,
    visitor: &mut impl FnMut(Node<'_>) -> Result<()>,
) -> Result<()> {
    for item in &condition.items {
        match item {
            Subcondition::Bool(expression) => visitor(Node::Expression(expression))?,
            Subcondition::Let { scrutinee, pattern } => {
                visitor(Node::Expression(scrutinee))?;
                visitor(Node::Pattern(pattern))?;
            }
        }
    }
    Ok(())
}

/// [`visit_mut`] every node of a condition, in evaluation order.
fn visit_condition_mut(
    condition: &mut Condition,
    visitor: &mut impl FnMut(NodeMut<'_>) -> Result<()>,
) -> Result<()> {
    for item in &mut condition.items {
        match item {
            Subcondition::Bool(expression) => visit_mut(NodeMut::Expression(expression), visitor)?,
            Subcondition::Let { scrutinee, pattern } => {
                visit_mut(NodeMut::Expression(scrutinee), visitor)?;
                visit_mut(NodeMut::Pattern(pattern), visitor)?;
            }
        }
    }
    Ok(())
}

/// [`visit`], for a visitor that rewrites the nodes it is given.
///
/// A visitor that replaces a node is walked into afterwards: the children visited are the
/// ones it leaves behind.
pub fn visit_mut(
    node: NodeMut<'_>,
    visitor: &mut impl FnMut(NodeMut<'_>) -> Result<()>,
) -> Result<()> {
    match node {
        NodeMut::Block(block) => {
            visitor(NodeMut::Block(block))?;
            for statement in &mut block.statements {
                match statement {
                    Statement::Local(local) => visit_mut(NodeMut::Local(local), visitor)?,
                    Statement::Expr(expression, _semi) => {
                        visit_mut(NodeMut::Expression(expression), visitor)?
                    }
                }
            }
        }
        NodeMut::Local(local) => {
            visitor(NodeMut::Local(local))?;
            visit_mut(NodeMut::Pattern(&mut local.pattern), visitor)?;
            match &mut local.init_value {
                Some(LocalInitValue::Expression(expression)) => {
                    visit_mut(NodeMut::Expression(expression), visitor)?
                }
                Some(LocalInitValue::Argument(_)) | None => {}
            }
            if let Some(diverge) = &mut local.diverge {
                visit_mut(NodeMut::Expression(diverge), visitor)?;
            }
        }
        NodeMut::Expression(expression) => {
            visitor(NodeMut::Expression(expression))?;
            match &mut expression.kind {
                ExpressionKind::Array(e) => {
                    for element in &mut e.elements {
                        visit_mut(NodeMut::Expression(element), visitor)?;
                    }
                }
                ExpressionKind::Assign(e) => {
                    visit_mut(NodeMut::Expression(&mut e.left), visitor)?;
                    visit_mut(NodeMut::Expression(&mut e.right), visitor)?;
                }
                ExpressionKind::Binary(e) => {
                    visit_mut(NodeMut::Expression(&mut e.left), visitor)?;
                    visit_mut(NodeMut::Expression(&mut e.right), visitor)?;
                }
                ExpressionKind::Block(e) => visit_mut(NodeMut::Block(&mut e.block), visitor)?,
                ExpressionKind::Break(e) => {
                    if let Some(value) = &mut e.value {
                        visit_mut(NodeMut::Expression(value), visitor)?;
                    }
                }
                ExpressionKind::Call(e) => {
                    visit_mut(NodeMut::Expression(&mut e.callable), visitor)?;
                    for argument in &mut e.arguments {
                        visit_mut(NodeMut::Expression(argument), visitor)?;
                    }
                }
                ExpressionKind::Cast(e) => visit_mut(NodeMut::Expression(&mut e.base), visitor)?,
                ExpressionKind::Closure(e) => {
                    for argument in &mut e.arguments {
                        visit_mut(NodeMut::Pattern(argument), visitor)?;
                    }
                    visit_mut(NodeMut::Expression(&mut e.body), visitor)?;
                }
                ExpressionKind::FieldAccess(e) => {
                    visit_mut(NodeMut::Expression(&mut e.base), visitor)?
                }
                ExpressionKind::ForLoop(e) => {
                    visit_mut(NodeMut::Expression(&mut e.iterable), visitor)?;
                    visit_mut(NodeMut::Expression(&mut e.into_iter), visitor)?;
                    visit_mut(NodeMut::Expression(&mut e.next), visitor)?;
                    visit_mut(NodeMut::Pattern(&mut e.pattern), visitor)?;
                    visit_mut(NodeMut::Block(&mut e.body), visitor)?;
                }
                ExpressionKind::Group(e) => visit_mut(NodeMut::Expression(&mut e.inner), visitor)?,
                ExpressionKind::If(e) => {
                    visit_condition_mut(&mut e.condition, visitor)?;
                    visit_mut(NodeMut::Block(&mut e.then), visitor)?;
                    if let Some(else_) = &mut e.else_ {
                        visit_mut(NodeMut::Expression(else_), visitor)?;
                    }
                }
                ExpressionKind::Index(e) => {
                    visit_mut(NodeMut::Expression(&mut e.base), visitor)?;
                    visit_mut(NodeMut::Expression(&mut e.index), visitor)?;
                }
                ExpressionKind::Loop(e) => visit_mut(NodeMut::Block(&mut e.body), visitor)?,
                ExpressionKind::Macro(e) => {
                    for argument in &mut e.arguments {
                        visit_mut(NodeMut::Expression(argument), visitor)?;
                    }
                }
                ExpressionKind::Match(e) => {
                    visit_mut(NodeMut::Expression(&mut e.base), visitor)?;
                    for arm in &mut e.arms {
                        visit_mut(NodeMut::Pattern(&mut arm.pattern), visitor)?;
                        if let Some(guard) = &mut arm.guard {
                            visit_mut(NodeMut::Expression(guard), visitor)?;
                        }
                        visit_mut(NodeMut::Expression(&mut arm.body), visitor)?;
                    }
                }
                ExpressionKind::MethodCall(e) => {
                    visit_mut(NodeMut::Expression(&mut e.receiver), visitor)?;
                    for argument in &mut e.arguments {
                        visit_mut(NodeMut::Expression(argument), visitor)?;
                    }
                }
                ExpressionKind::Parenthesized(e) => {
                    visit_mut(NodeMut::Expression(&mut e.inner), visitor)?
                }
                ExpressionKind::Range(e) => {
                    if let Some(start) = &mut e.start {
                        visit_mut(NodeMut::Expression(start), visitor)?;
                    }
                    if let Some(end) = &mut e.end {
                        visit_mut(NodeMut::Expression(end), visitor)?;
                    }
                }
                ExpressionKind::Reference(e) => {
                    visit_mut(NodeMut::Expression(&mut e.base), visitor)?
                }
                ExpressionKind::Repeat(e) => visit_mut(NodeMut::Expression(&mut e.value), visitor)?,
                ExpressionKind::Return(e) => {
                    if let Some(value) = &mut e.value {
                        visit_mut(NodeMut::Expression(value), visitor)?;
                    }
                }
                ExpressionKind::StructOrVariant(e) => {
                    for field in &mut e.fields {
                        visit_mut(NodeMut::Expression(&mut field.value), visitor)?;
                    }
                    if let Some(rest) = &mut e.rest {
                        visit_mut(NodeMut::Expression(rest), visitor)?;
                    }
                }
                ExpressionKind::Tuple(e) => {
                    for field in &mut e.fields {
                        visit_mut(NodeMut::Expression(field), visitor)?;
                    }
                }
                ExpressionKind::Unary(e) => visit_mut(NodeMut::Expression(&mut e.base), visitor)?,
                ExpressionKind::Unsize(e) => visit_mut(NodeMut::Expression(&mut e.base), visitor)?,
                ExpressionKind::WhileLoop(e) => {
                    visit_condition_mut(&mut e.condition, visitor)?;
                    visit_mut(NodeMut::Block(&mut e.body), visitor)?;
                }
                ExpressionKind::Const(_)
                | ExpressionKind::ConstParameter(_)
                | ExpressionKind::Continue(_)
                | ExpressionKind::FunctionPointer(_)
                | ExpressionKind::Literal(_)
                | ExpressionKind::LocalBindingValue(_)
                | ExpressionKind::Static(_)
                | ExpressionKind::UnitStructOrVariantValue(_) => {}
            }
        }
        NodeMut::Pattern(pattern) => {
            visitor(NodeMut::Pattern(pattern))?;
            match pattern.kind_mut() {
                PatternKind::NewBinding(p) => {
                    if let Some(subpattern) = p.subpattern_mut() {
                        visit_mut(NodeMut::Pattern(subpattern), visitor)?;
                    }
                }
                PatternKind::Or(p) => {
                    for case in &mut p.cases {
                        visit_mut(NodeMut::Pattern(case), visitor)?;
                    }
                }
                PatternKind::Parenthesized(p) => {
                    visit_mut(NodeMut::Pattern(&mut p.inner), visitor)?
                }
                PatternKind::Range(p) => {
                    if let Some(start) = &mut p.start {
                        visit_mut(NodeMut::Expression(start), visitor)?;
                    }
                    if let Some(end) = &mut p.end {
                        visit_mut(NodeMut::Expression(end), visitor)?;
                    }
                }
                PatternKind::Reference(p) => visit_mut(NodeMut::Pattern(&mut p.inner), visitor)?,
                PatternKind::Slice(p) => {
                    for element in &mut p.elements {
                        visit_mut(NodeMut::Pattern(element), visitor)?;
                    }
                }
                PatternKind::StructOrVariant(p) => {
                    for field in p.fields.fields_mut() {
                        visit_mut(NodeMut::Pattern(&mut field.pattern), visitor)?;
                    }
                }
                PatternKind::Tuple(p) => {
                    for field in &mut p.fields {
                        visit_mut(NodeMut::Pattern(field), visitor)?;
                    }
                }
                PatternKind::Const(_)
                | PatternKind::Literal(_)
                | PatternKind::Rest(_)
                | PatternKind::Wild(_) => {}
            }
        }
    }
    Ok(())
}
