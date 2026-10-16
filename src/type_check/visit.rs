//! Traversal of an analysed body: one function per direction, both reaching every node.

use crate::{
    error::Result,
    type_check::{
        block::Block,
        expression::{Expression, ExpressionKind},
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
    match node {
        Node::Block(block) => {
            for statement in &block.statements {
                match statement {
                    Statement::Local(local) => visit(Node::Local(local), visitor)?,
                    Statement::Expr(expression, _semi) => {
                        visit(Node::Expression(expression), visitor)?
                    }
                }
            }
        }
        Node::Local(local) => {
            visit(Node::Pattern(&local.pattern), visitor)?;
            match &local.init_value {
                Some(LocalInitValue::Expression(expression)) => {
                    visit(Node::Expression(expression), visitor)?
                }
                // An argument is bound by the caller, so there is no initializer to walk.
                Some(LocalInitValue::Argument(_)) | None => {}
            }
            if let Some(diverge) = &local.diverge {
                visit(Node::Expression(diverge), visitor)?;
            }
        }
        Node::Expression(expression) => match &expression.kind {
            ExpressionKind::Array(e) => {
                for element in &e.elements {
                    visit(Node::Expression(element), visitor)?;
                }
            }
            ExpressionKind::Assign(e) => {
                visit(Node::Expression(&e.left), visitor)?;
                visit(Node::Expression(&e.right), visitor)?;
            }
            ExpressionKind::Binary(e) => {
                visit(Node::Expression(&e.left), visitor)?;
                visit(Node::Expression(&e.right), visitor)?;
            }
            ExpressionKind::Block(e) => visit(Node::Block(&e.block), visitor)?,
            ExpressionKind::Break(e) => {
                if let Some(value) = &e.value {
                    visit(Node::Expression(value), visitor)?;
                }
            }
            ExpressionKind::Call(e) => {
                visit(Node::Expression(&e.callable), visitor)?;
                for argument in &e.arguments {
                    visit(Node::Expression(argument), visitor)?;
                }
            }
            ExpressionKind::Cast(e) => visit(Node::Expression(&e.base), visitor)?,
            ExpressionKind::Closure(e) => {
                for argument in &e.arguments {
                    visit(Node::Pattern(argument), visitor)?;
                }
                visit(Node::Expression(&e.body), visitor)?;
            }
            ExpressionKind::FieldAccess(e) => visit(Node::Expression(&e.base), visitor)?,
            ExpressionKind::ForLoop(e) => {
                visit(Node::Pattern(&e.pattern), visitor)?;
                visit(Node::Expression(&e.iterator), visitor)?;
                visit(Node::Block(&e.body), visitor)?;
            }
            ExpressionKind::Group(e) => visit(Node::Expression(&e.inner), visitor)?,
            ExpressionKind::If(e) => {
                visit(Node::Expression(&e.condition), visitor)?;
                visit(Node::Block(&e.then), visitor)?;
                if let Some(else_) = &e.else_ {
                    visit(Node::Expression(else_), visitor)?;
                }
            }
            ExpressionKind::IfLet(e) => {
                visit(Node::Expression(&e.scrutinee), visitor)?;
                visit(Node::Pattern(&e.pattern), visitor)?;
                visit(Node::Block(&e.then), visitor)?;
                if let Some(else_) = &e.else_ {
                    visit(Node::Expression(else_), visitor)?;
                }
            }
            ExpressionKind::Index(e) => {
                visit(Node::Expression(&e.base), visitor)?;
                visit(Node::Expression(&e.index), visitor)?;
            }
            ExpressionKind::Loop(e) => visit(Node::Block(&e.body), visitor)?,
            ExpressionKind::Macro(e) => {
                for argument in &e.arguments {
                    visit(Node::Expression(argument), visitor)?;
                }
            }
            ExpressionKind::Match(e) => {
                visit(Node::Expression(&e.base), visitor)?;
                for arm in &e.arms {
                    visit(Node::Pattern(&arm.pattern), visitor)?;
                    if let Some(guard) = &arm.guard {
                        visit(Node::Expression(guard), visitor)?;
                    }
                    visit(Node::Expression(&arm.body), visitor)?;
                }
            }
            ExpressionKind::MethodCall(e) => {
                visit(Node::Expression(&e.receiver), visitor)?;
                for argument in &e.arguments {
                    visit(Node::Expression(argument), visitor)?;
                }
            }
            ExpressionKind::Parenthesized(e) => visit(Node::Expression(&e.inner), visitor)?,
            ExpressionKind::Range(e) => {
                if let Some(start) = &e.start {
                    visit(Node::Expression(start), visitor)?;
                }
                if let Some(end) = &e.end {
                    visit(Node::Expression(end), visitor)?;
                }
            }
            ExpressionKind::Reference(e) => visit(Node::Expression(&e.base), visitor)?,
            ExpressionKind::Repeat(e) => visit(Node::Expression(&e.value), visitor)?,
            ExpressionKind::Return(e) => {
                if let Some(value) = &e.value {
                    visit(Node::Expression(value), visitor)?;
                }
            }
            ExpressionKind::StructOrVariant(e) => {
                for field in &e.fields {
                    visit(Node::Expression(&field.value), visitor)?;
                }
                if let Some(rest) = &e.rest {
                    visit(Node::Expression(rest), visitor)?;
                }
            }
            ExpressionKind::Tuple(e) => {
                for field in &e.fields {
                    visit(Node::Expression(field), visitor)?;
                }
            }
            ExpressionKind::Unary(e) => visit(Node::Expression(&e.base), visitor)?,
            ExpressionKind::Unsize(e) => visit(Node::Expression(&e.base), visitor)?,
            ExpressionKind::WhileLoop(e) => {
                visit(Node::Expression(&e.condition), visitor)?;
                visit(Node::Block(&e.body), visitor)?;
            }
            ExpressionKind::Const(_)
            | ExpressionKind::ConstParameter(_)
            | ExpressionKind::Continue(_)
            | ExpressionKind::FunctionPointer(_)
            | ExpressionKind::Literal(_)
            | ExpressionKind::LocalBindingValue(_)
            | ExpressionKind::UnitStructOrVariantValue(_) => {}
        },
        Node::Pattern(pattern) => match pattern.kind() {
            PatternKind::NewBinding(p) => {
                if let Some(subpattern) = p.subpattern() {
                    visit(Node::Pattern(subpattern), visitor)?;
                }
            }
            PatternKind::Or(p) => {
                for case in &p.cases {
                    visit(Node::Pattern(case), visitor)?;
                }
            }
            PatternKind::Parenthesized(p) => visit(Node::Pattern(&p.inner), visitor)?,
            PatternKind::Range(p) => {
                if let Some(start) = &p.start {
                    visit(Node::Expression(start), visitor)?;
                }
                if let Some(end) = &p.end {
                    visit(Node::Expression(end), visitor)?;
                }
            }
            PatternKind::Reference(p) => visit(Node::Pattern(&p.inner), visitor)?,
            PatternKind::Slice(p) => {
                for element in &p.elements {
                    visit(Node::Pattern(element), visitor)?;
                }
            }
            PatternKind::StructOrVariant(p) => {
                for field in p.fields.fields() {
                    visit(Node::Pattern(&field.pattern), visitor)?;
                }
            }
            PatternKind::Tuple(p) => {
                for field in &p.fields {
                    visit(Node::Pattern(field), visitor)?;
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
                    visit_mut(NodeMut::Pattern(&mut e.pattern), visitor)?;
                    visit_mut(NodeMut::Expression(&mut e.iterator), visitor)?;
                    visit_mut(NodeMut::Block(&mut e.body), visitor)?;
                }
                ExpressionKind::Group(e) => visit_mut(NodeMut::Expression(&mut e.inner), visitor)?,
                ExpressionKind::If(e) => {
                    visit_mut(NodeMut::Expression(&mut e.condition), visitor)?;
                    visit_mut(NodeMut::Block(&mut e.then), visitor)?;
                    if let Some(else_) = &mut e.else_ {
                        visit_mut(NodeMut::Expression(else_), visitor)?;
                    }
                }
                ExpressionKind::IfLet(e) => {
                    visit_mut(NodeMut::Expression(&mut e.scrutinee), visitor)?;
                    visit_mut(NodeMut::Pattern(&mut e.pattern), visitor)?;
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
                    visit_mut(NodeMut::Expression(&mut e.condition), visitor)?;
                    visit_mut(NodeMut::Block(&mut e.body), visitor)?;
                }
                ExpressionKind::Const(_)
                | ExpressionKind::ConstParameter(_)
                | ExpressionKind::Continue(_)
                | ExpressionKind::FunctionPointer(_)
                | ExpressionKind::Literal(_)
                | ExpressionKind::LocalBindingValue(_)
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
