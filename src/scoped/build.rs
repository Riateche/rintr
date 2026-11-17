//! Building the [scoped tree](super) out of `syn`.
//!
//! This is the single authoritative statement of which constructs open a scope and what sits
//! inside each one.
//!
//! | construct | opens | inside it | outside it |
//! |---|---|---|---|
//! | `mod`, type, trait, `impl`, `fn` | its own named or `impl` scope | its items | |
//! | function body | nothing | | the body's statements belong to the `fn` scope |
//! | `{ .. }`, `unsafe { .. }`, `const { .. }` | `Block` | its statements | |
//! | `loop { .. }` | `Block` (the body's) | the body | |
//! | `while c { .. }` | `WhileLoop` | the condition, with the patterns of its `let`s, and the body | |
//! | `for p in e { .. }` | `ForLoop` | the pattern and the body | the iterable |
//! | `if c { .. } else ..` | `IfThen` | the condition, with the patterns of its `let`s, and the then branch | the `else` branch, which gets its own `Block` if it is one |
//! | `match e { arms }` | one `MatchArm` per arm | each arm's pattern, guard and body | the scrutinee |
//! | `e?` | two `MatchArm`s | the arms analysis desugars it into | the base expression |
//! | `\|a\| ..` | `Closure` | the parameters and the body | |
//!
//! Anything analysis rejects becomes [`ExprKind::Unsupported`] -- or [`ExprKind::MisplacedLet`],
//! for a `let` that is not valid where it stands -- and gets no scopes inside it: analysis
//! stops at the node, so a scope further in is one nothing could enter.

use {
    super::ClosureSpans,
    crate::{
        context::LoadContext,
        error::Result,
        init_scopes::{
            init_scopes_for_item, prepare_const_arg, prepare_const_args_in_generic_arguments,
            prepare_const_args_in_path, prepare_const_args_in_pattern,
            prepare_const_args_in_patterns, prepare_const_args_in_return_type,
            prepare_const_args_in_type,
        },
        join_spans,
        scope::UnnamedScopeKind,
        scope_path::ScopePath,
        scoped::{
            Arm, Block, Condition, Expr, ExprKind, FieldValue, Local, Stmt, Subcondition,
            UnsupportedExpr,
        },
    },
    proc_macro2::Span,
    std::sync::Arc,
    syn::{parse::Parser, punctuated::Punctuated, spanned::Spanned},
};

/// The macros analysis implements. Kept in step with `MacroExpression::new`.
const BUILTIN_MACROS: [&str; 3] = ["println_old", "assert", "assert_eq"];

/// The span of a node that is cheap to span: a single token, a delimiter, a type, a path.
///
/// [`Spanned::span`] materializes the node's entire token stream to find its first and last
/// token, so it is `O(subtree)`. That is fine for a leaf and ruinous for an interior node --
/// this tree is built for every body in every package, so an `O(subtree)` span per node is
/// `O(size * depth)` over the whole of each package. Interior nodes are spanned with [`join`]
/// instead, from the child spans already computed and the delimiter tokens that carry theirs
/// directly.
fn span_of(node: &impl Spanned) -> Span {
    node.span().into_owned()
}

/// The delimiter span of a macro invocation's body.
fn macro_delim_span(delimiter: &syn::MacroDelimiter) -> &proc_macro2::extra::DelimSpan {
    match delimiter {
        syn::MacroDelimiter::Paren(delim) => &delim.span,
        syn::MacroDelimiter::Brace(delim) => &delim.span,
        syn::MacroDelimiter::Bracket(delim) => &delim.span,
    }
}

/// Span an interior node from `extent`, unless attributes precede it and widen it.
///
/// Attributes on an expression are rare enough that falling back to the generic span is not
/// worth avoiding, and it keeps the result identical to what `Spanned` would have produced.
fn with_attrs(attrs: &[syn::Attribute], expr: &syn::Expr, extent: impl FnOnce() -> Span) -> Span {
    if attrs.is_empty() {
        extent()
    } else {
        span_of(expr)
    }
}

/// Extent of an `if`: from the keyword to the end of whichever branch comes last.
fn if_span(expr: &syn::ExprIf, else_: Option<&Expr>, outer: &syn::Expr) -> Span {
    with_attrs(&expr.attrs, outer, || {
        let end = match else_ {
            Some(else_) => else_.span.clone(),
            None => expr.then_branch.brace_token.span.close(),
        };
        join_spans(&expr.if_token.span, &end)
    })
}

/// Span of a loop or block's leading token: its label if it has one, else the keyword.
fn head_span(label: Option<&syn::Label>, keyword: &Span) -> Span {
    match label {
        Some(label) => span_of(&label.name),
        None => keyword.clone(),
    }
}

/// Build the statements of `block` as part of `scope_path`, without opening a scope.
///
/// This is the form a function body takes: `syn` represents it as a block, but its contents
/// belong directly to the function scope.
pub fn build_block(
    context: &mut LoadContext,
    scope_path: &ScopePath,
    block: &syn::Block,
) -> Result<Block> {
    let mut statements = Vec::with_capacity(block.stmts.len());
    for statement in &block.stmts {
        statements.extend(build_stmt(context, scope_path, statement)?);
    }
    Ok(Block {
        span: span_of(block),
        close_brace: block.brace_token.span.close(),
        statements,
    })
}

/// Open a `Block` scope for `block` and build its statements there.
fn build_block_scope(
    context: &mut LoadContext,
    scope_path: &ScopePath,
    block: &syn::Block,
) -> Result<(ScopePath, Block)> {
    let block_scope_path = context
        .packages
        .add_unnamed_scope(scope_path, UnnamedScopeKind::Block)?;
    let built = build_block(context, &block_scope_path, block)?;
    Ok((block_scope_path, built))
}

/// Build one statement, or nothing for a statement that is only a declaration.
fn build_stmt(
    context: &mut LoadContext,
    scope_path: &ScopePath,
    statement: &syn::Stmt,
) -> Result<Option<Stmt>> {
    Ok(Some(match statement {
        syn::Stmt::Local(local) => {
            prepare_const_args_in_pattern(context, scope_path, &local.pat)?;
            Stmt::Local(Box::new(Local {
                span: span_of(local),
                pat: Arc::new(local.pat.clone()),
                init: local
                    .init
                    .as_ref()
                    .map(|init| build_expr(context, scope_path, &init.expr))
                    .transpose()?,
                diverge: local
                    .init
                    .as_ref()
                    .and_then(|init| init.diverge.as_ref())
                    .map(|(_else, diverge)| build_expr(context, scope_path, diverge))
                    .transpose()?,
            }))
        }
        // An item declares something and evaluates to nothing: scope initialization gives it
        // its scope and its namespace entry, and there is no statement left to run.
        syn::Stmt::Item(item) => {
            init_scopes_for_item(context, scope_path, item.clone())?;
            return Ok(None);
        }
        syn::Stmt::Expr(expr, semi) => Stmt::Expr {
            expr: build_box_expr(context, scope_path, expr)?,
            semi_token: semi.clone(),
        },
        // A macro statement is an expression statement; the expression layer is the only
        // place that knows how to handle an invocation, so it is one here too.
        syn::Stmt::Macro(statement) => Stmt::Expr {
            expr: Box::new(Expr {
                // The invocation, not the statement: the trailing semicolon is not part of
                // what a diagnostic about the macro should underline.
                span: span_of(&statement.mac),
                kind: build_macro(context, scope_path, &statement.mac)?,
            }),
            semi_token: statement.semi_token.clone(),
        },
    }))
}

/// Build `expr` as part of `scope_path`, opening scopes for the constructs inside it.
pub fn build_expr(
    context: &mut LoadContext,
    scope_path: &ScopePath,
    expr: &syn::Expr,
) -> Result<Expr> {
    let outer = expr;
    let (kind, span) = match expr {
        syn::Expr::Array(expr) => (
            ExprKind::Array {
                elements: build_exprs(context, scope_path, &expr.elems)?,
            },
            with_attrs(&expr.attrs, outer, || {
                expr.bracket_token.span.join().clone()
            }),
        ),
        syn::Expr::Assign(expr) => {
            let left = build_box_expr(context, scope_path, &expr.left)?;
            let right = build_box_expr(context, scope_path, &expr.right)?;
            let span = with_attrs(&expr.attrs, outer, || join_spans(&left.span, &right.span));
            (ExprKind::Assign { left, right }, span)
        }
        syn::Expr::Binary(expr) => {
            let left = build_box_expr(context, scope_path, &expr.left)?;
            let right = build_box_expr(context, scope_path, &expr.right)?;
            let span = with_attrs(&expr.attrs, outer, || join_spans(&left.span, &right.span));
            (
                ExprKind::Binary {
                    op: expr.op.clone(),
                    left,
                    right,
                },
                span,
            )
        }
        syn::Expr::Block(expr) => {
            let (scope, block) = build_block_scope(context, scope_path, &expr.block)?;
            let span = with_attrs(&expr.attrs, outer, || match &expr.label {
                Some(label) => {
                    join_spans(&span_of(&label.name), &expr.block.brace_token.span.close())
                }
                None => expr.block.brace_token.span.join().clone(),
            });
            (
                ExprKind::Block {
                    label: expr.label.clone(),
                    scope,
                    block,
                },
                span,
            )
        }
        syn::Expr::Const(expr) => {
            let (scope, block) = build_block_scope(context, scope_path, &expr.block)?;
            let span = with_attrs(&expr.attrs, outer, || {
                join_spans(&expr.const_token.span, &expr.block.brace_token.span.close())
            });
            (
                ExprKind::Block {
                    label: None,
                    scope,
                    block,
                },
                span,
            )
        }
        syn::Expr::Unsafe(expr) => {
            let (scope, block) = build_block_scope(context, scope_path, &expr.block)?;
            let span = with_attrs(&expr.attrs, outer, || {
                join_spans(
                    &expr.unsafe_token.span,
                    &expr.block.brace_token.span.close(),
                )
            });
            (
                ExprKind::Block {
                    label: None,
                    scope,
                    block,
                },
                span,
            )
        }
        syn::Expr::Break(expr) => {
            let value = build_option_box_expr(context, scope_path, expr.expr.as_deref())?;
            let span = with_attrs(&expr.attrs, outer, || {
                let end = match (&value, &expr.label) {
                    (Some(value), _) => value.span.clone(),
                    (None, Some(label)) => span_of(label),
                    (None, None) => return expr.break_token.span.clone(),
                };
                join_spans(&expr.break_token.span, &end)
            });
            (
                ExprKind::Break {
                    label: expr.label.clone(),
                    value,
                },
                span,
            )
        }
        syn::Expr::Call(expr) => {
            let callable = build_box_expr(context, scope_path, &expr.func)?;
            let span = with_attrs(&expr.attrs, outer, || {
                join_spans(&callable.span, &expr.paren_token.span.close())
            });
            (
                ExprKind::Call {
                    func_span: callable.span.clone(),
                    callable,
                    arguments: build_exprs(context, scope_path, &expr.args)?,
                },
                span,
            )
        }
        syn::Expr::Cast(expr) => {
            prepare_const_args_in_type(context, scope_path, &expr.ty)?;
            let base = build_box_expr(context, scope_path, &expr.expr)?;
            let ty_span = span_of(&expr.ty);
            let span = with_attrs(&expr.attrs, outer, || join_spans(&base.span, &ty_span));
            (
                ExprKind::Cast {
                    ty: (*expr.ty).clone(),
                    ty_span,
                    as_span: expr.as_token.span.clone(),
                    base,
                },
                span,
            )
        }
        syn::Expr::Closure(expr) => {
            let scope = context
                .packages
                .add_unnamed_scope(scope_path, UnnamedScopeKind::Closure)?;
            prepare_const_args_in_patterns(context, &scope, &expr.inputs)?;
            prepare_const_args_in_return_type(context, &scope, &expr.output)?;
            let body = build_box_expr(context, &scope, &expr.body)?;
            // A closure's head can begin with `for<..>`, `static`, `async` or `move`, so
            // there is no one leading token to join from.
            (
                ExprKind::Closure {
                    scope,
                    body,
                    move_: expr.capture.clone(),
                    arguments: expr.inputs.clone(),
                    return_type: expr.output.clone(),
                    spans: Arc::new(ClosureSpans {
                        full: span_of(expr),
                        move_: expr.capture.clone(),
                        or1_token: expr.inputs_begin.clone(),
                        or2_token: expr.inputs_end.clone(),
                        arguments: join_spans(
                            &join_spans(&expr.inputs_begin.span, &expr.inputs.span()),
                            &expr.inputs_end.span,
                        ),
                        return_type: match &expr.output {
                            // TODO: refine to last expression span
                            syn::ReturnType::Default => expr.body.span().into_owned(),
                            syn::ReturnType::Type(_, type_) => type_.span().into_owned(),
                        },
                    }),
                },
                span_of(expr),
            )
        }
        syn::Expr::Continue(expr) => {
            let span = with_attrs(&expr.attrs, outer, || match &expr.label {
                Some(label) => join_spans(&expr.continue_token.span, &span_of(label)),
                None => expr.continue_token.span.clone(),
            });
            (
                ExprKind::Continue {
                    label: expr.label.clone(),
                },
                span,
            )
        }
        syn::Expr::Field(expr) => {
            let base = build_box_expr(context, scope_path, &expr.base)?;
            let span = with_attrs(&expr.attrs, outer, || {
                join_spans(&base.span, &span_of(&expr.member))
            });
            (
                ExprKind::FieldAccess {
                    member: expr.member.clone(),
                    base_span: base.span.clone(),
                    base,
                },
                span,
            )
        }
        syn::Expr::ForLoop(expr) => {
            // The iterable is evaluated before the pattern binds, so it belongs to the
            // enclosing scope -- built before the loop scope is entered, as Rust evaluates it.
            let iterator = build_box_expr(context, scope_path, &expr.expr)?;
            let scope = context
                .packages
                .add_unnamed_scope(scope_path, UnnamedScopeKind::ForLoop)?;
            prepare_const_args_in_pattern(context, &scope, &expr.pat)?;
            let body = build_block(context, &scope, &expr.body)?;
            let span = with_attrs(&expr.attrs, outer, || {
                join_spans(
                    &head_span(expr.label.as_ref(), &expr.for_token.span),
                    &expr.body.brace_token.span.close(),
                )
            });
            (
                ExprKind::ForLoop {
                    label: expr.label.clone(),
                    pat: Arc::new((*expr.pat).clone()),
                    scope,
                    iterator,
                    body,
                },
                span,
            )
        }
        syn::Expr::Group(expr) => (
            ExprKind::Group {
                inner: build_box_expr(context, scope_path, &expr.expr)?,
            },
            span_of(expr),
        ),
        syn::Expr::If(expr) => {
            let scope = context
                .packages
                .add_unnamed_scope(scope_path, UnnamedScopeKind::IfThen)?;
            // The `else` branch is outside this scope: the condition's bindings are not in
            // scope there. A block `else` opens a scope of its own.
            let else_ = build_option_box_expr(
                context,
                scope_path,
                expr.else_branch.as_ref().map(|(_else, expr)| &**expr),
            )?;
            let condition = build_condition(context, &scope, &expr.cond)?;
            let then = build_block(context, &scope, &expr.then_branch)?;
            let span = if_span(expr, else_.as_deref(), outer);
            (
                ExprKind::If {
                    scope,
                    condition,
                    then,
                    else_,
                },
                span,
            )
        }
        syn::Expr::Index(expr) => {
            let base = build_box_expr(context, scope_path, &expr.expr)?;
            let span = with_attrs(&expr.attrs, outer, || {
                join_spans(&base.span, &expr.bracket_token.span.close())
            });
            (
                ExprKind::Index {
                    bracket_span: expr.bracket_token.span.open(),
                    base,
                    index: build_box_expr(context, scope_path, &expr.index)?,
                },
                span,
            )
        }
        syn::Expr::Lit(expr) => {
            let span = with_attrs(&expr.attrs, outer, || span_of(&expr.lit));
            (
                ExprKind::Literal {
                    lit: expr.lit.clone(),
                },
                span,
            )
        }
        syn::Expr::Loop(expr) => {
            let (scope, body) = build_block_scope(context, scope_path, &expr.body)?;
            let span = with_attrs(&expr.attrs, outer, || {
                join_spans(
                    &head_span(expr.label.as_ref(), &expr.loop_token.span),
                    &expr.body.brace_token.span.close(),
                )
            });
            (
                ExprKind::Loop {
                    label: expr.label.clone(),
                    scope,
                    body,
                },
                span,
            )
        }
        syn::Expr::Macro(expr) => {
            let span = with_attrs(&expr.attrs, outer, || {
                join_spans(
                    &span_of(&expr.mac.path),
                    &macro_delim_span(&expr.mac.delimiter).close(),
                )
            });
            (build_macro(context, scope_path, &expr.mac)?, span)
        }
        syn::Expr::Match(expr) => {
            let scrutinee = build_box_expr(context, scope_path, &expr.expr)?;
            let mut arms = Vec::with_capacity(expr.arms.len());
            for arm in &expr.arms {
                let scope = context
                    .packages
                    .add_unnamed_scope(scope_path, UnnamedScopeKind::MatchArm)?;
                // `syn` parses an arm's `if` guard as part of its pattern.
                let (pat, guard) = match &arm.pat {
                    syn::Pat::Guard(pat) => (&*pat.pat, Some(&pat.guard)),
                    pat => (pat, None),
                };
                prepare_const_args_in_pattern(context, &scope, pat)?;
                arms.push(Arm {
                    span: span_of(arm),
                    pat: Arc::new(pat.clone()),
                    // The guard sees the pattern's bindings, so it belongs to the arm scope
                    // just as the body does.
                    guard: guard
                        .map(|guard| build_guard(context, &scope, guard))
                        .transpose()?,
                    body: build_expr(context, &scope, &arm.body)?,
                    scope,
                });
            }
            let span = with_attrs(&expr.attrs, outer, || {
                join_spans(&expr.match_token.span, &expr.brace_token.span.close())
            });
            (ExprKind::Match { scrutinee, arms }, span)
        }
        syn::Expr::MethodCall(expr) => {
            if let Some(turbofish) = &expr.turbofish {
                prepare_const_args_in_generic_arguments(context, scope_path, turbofish)?;
            }
            let receiver = build_box_expr(context, scope_path, &expr.receiver)?;
            let span = with_attrs(&expr.attrs, outer, || {
                join_spans(&receiver.span, &expr.paren_token.span.close())
            });
            (
                ExprKind::MethodCall {
                    method: expr.method.clone(),
                    turbofish: expr.turbofish.clone(),
                    receiver,
                    arguments: build_exprs(context, scope_path, &expr.args)?,
                },
                span,
            )
        }
        syn::Expr::Paren(expr) => (
            ExprKind::Parenthesized {
                inner: build_box_expr(context, scope_path, &expr.expr)?,
            },
            with_attrs(&expr.attrs, outer, || expr.paren_token.span.join().clone()),
        ),
        syn::Expr::Path(expr) => {
            if let Some(qself) = &expr.qself {
                prepare_const_args_in_type(context, scope_path, &qself.ty)?;
            }
            prepare_const_args_in_path(context, scope_path, &expr.path)?;
            (
                ExprKind::Path {
                    path: Arc::new(expr.clone()),
                },
                span_of(expr),
            )
        }
        syn::Expr::Range(expr) => (
            ExprKind::Range {
                start: build_option_box_expr(context, scope_path, expr.start.as_deref())?,
                end: build_option_box_expr(context, scope_path, expr.end.as_deref())?,
                is_inclusive: matches!(expr.limits, syn::RangeLimits::Closed(_)),
            },
            span_of(expr),
        ),
        syn::Expr::Reference(expr) => {
            let base = build_box_expr(context, scope_path, &expr.expr)?;
            let span = with_attrs(&expr.attrs, outer, || {
                join_spans(&expr.and_token.span, &base.span)
            });
            (
                ExprKind::Reference {
                    is_mutable: expr.mutability.is_some(),
                    is_raw: false,
                    base,
                },
                span,
            )
        }
        syn::Expr::RawAddr(expr) => {
            let base = build_box_expr(context, scope_path, &expr.expr)?;
            let span = with_attrs(&expr.attrs, outer, || {
                join_spans(&expr.and_token.span, &base.span)
            });
            (
                ExprKind::Reference {
                    is_mutable: matches!(expr.mutability, syn::PointerMutability::Mut(_)),
                    is_raw: true,
                    base,
                },
                span,
            )
        }
        syn::Expr::Repeat(expr) => {
            // The length is a const argument rather than a sub-expression, so it needs the
            // body an anonymous const gets, not the typed expression the value gets.
            prepare_const_arg(context, scope_path, &expr.len)?;
            (
                ExprKind::Repeat {
                    len: (*expr.len).clone(),
                    value: build_box_expr(context, scope_path, &expr.expr)?,
                },
                with_attrs(&expr.attrs, outer, || {
                    expr.bracket_token.span.join().clone()
                }),
            )
        }
        syn::Expr::Return(expr) => {
            let value = build_option_box_expr(context, scope_path, expr.expr.as_deref())?;
            let span = with_attrs(&expr.attrs, outer, || match &value {
                Some(value) => join_spans(&expr.return_token.span, &value.span),
                None => expr.return_token.span.clone(),
            });
            (ExprKind::Return { value }, span)
        }
        syn::Expr::Struct(expr) => {
            if let Some(qself) = &expr.qself {
                prepare_const_args_in_type(context, scope_path, &qself.ty)?;
            }
            prepare_const_args_in_path(context, scope_path, &expr.path)?;
            let mut fields = Vec::with_capacity(expr.fields.len());
            for field in &expr.fields {
                fields.push(FieldValue {
                    span: span_of(field),
                    member: field.member.clone(),
                    value: build_expr(context, scope_path, &field.expr)?,
                });
            }
            // With a qualified self the head is `<`, which is not reachable from here.
            let span = if expr.qself.is_some() {
                span_of(expr)
            } else {
                with_attrs(&expr.attrs, outer, || {
                    join_spans(&span_of(&expr.path), &expr.brace_token.span.close())
                })
            };
            (
                ExprKind::StructOrVariant {
                    qself: expr.qself.clone(),
                    path: expr.path.clone(),
                    fields,
                    rest: build_option_box_expr(context, scope_path, expr.rest.as_deref())?,
                },
                span,
            )
        }
        syn::Expr::Try(expr) => {
            let base = build_box_expr(context, scope_path, &expr.expr)?;
            let span = with_attrs(&expr.attrs, outer, || {
                join_spans(&base.span, &expr.question_token.span)
            });
            (
                ExprKind::Try {
                    question_span: expr.question_token.span.clone(),
                    base_span: base.span.clone(),
                    base,
                },
                span,
            )
        }
        syn::Expr::Tuple(expr) => (
            ExprKind::Tuple {
                fields: build_exprs(context, scope_path, &expr.elems)?,
            },
            with_attrs(&expr.attrs, outer, || expr.paren_token.span.join().clone()),
        ),
        syn::Expr::Unary(expr) => {
            let base = build_box_expr(context, scope_path, &expr.expr)?;
            let op_span = span_of(&expr.op);
            let span = with_attrs(&expr.attrs, outer, || join_spans(&op_span, &base.span));
            (
                ExprKind::Unary {
                    op: expr.op.clone(),
                    base,
                },
                span,
            )
        }
        syn::Expr::While(expr) => {
            let scope = context
                .packages
                .add_unnamed_scope(scope_path, UnnamedScopeKind::WhileLoop)?;
            let condition = build_condition(context, &scope, &expr.cond)?;
            let body = build_block(context, &scope, &expr.body)?;
            let span = with_attrs(&expr.attrs, outer, || {
                join_spans(
                    &head_span(expr.label.as_ref(), &expr.while_token.span),
                    &expr.body.brace_token.span.close(),
                )
            });
            (
                ExprKind::While {
                    label: expr.label.clone(),
                    while_span: expr.while_token.span.clone(),
                    scope,
                    condition,
                    body,
                },
                span,
            )
        }
        syn::Expr::Async(_) => (ExprKind::Unsupported(UnsupportedExpr::Async), span_of(expr)),
        syn::Expr::Await(_) => (ExprKind::Unsupported(UnsupportedExpr::Await), span_of(expr)),
        syn::Expr::Infer(_) => (ExprKind::Unsupported(UnsupportedExpr::Infer), span_of(expr)),
        syn::Expr::Let(_) => (ExprKind::MisplacedLet, span_of(expr)),
        syn::Expr::TryBlock(_) => (
            ExprKind::Unsupported(UnsupportedExpr::TryBlock),
            span_of(expr),
        ),
        syn::Expr::Yield(_) => (ExprKind::Unsupported(UnsupportedExpr::Yield), span_of(expr)),
        _ => (ExprKind::Unsupported(UnsupportedExpr::Other), span_of(expr)),
    };
    Ok(Expr { span, kind })
}

/// Build the condition of an `if` or a `while`, all of which belongs to `scope`.
///
/// A `let` is only a link of the chain when it is an operand of the condition's outermost
/// `&&`s. Anywhere else -- in parentheses, under `||` -- it is not valid Rust, and is left to
/// [`build_expr`] to turn into [`ExprKind::MisplacedLet`].
fn build_condition(
    context: &mut LoadContext,
    scope: &ScopePath,
    condition: &syn::Expr,
) -> Result<Condition> {
    let mut links = Vec::new();
    if is_let_chain(condition) {
        push_condition_links(context, scope, condition, &mut links)?;
    } else {
        links.push(Subcondition::Bool(build_expr(context, scope, condition)?));
    }
    Ok(Condition { items: links })
}

/// Build the guard of a match arm, which belongs to the arm's `scope`.
///
/// A guard takes the same chains an `if` condition does, but only a plain condition is
/// implemented. So a chain is valid Rust that is unsupported, rather than a misplaced `let`.
fn build_guard(context: &mut LoadContext, scope: &ScopePath, guard: &syn::Expr) -> Result<Expr> {
    if is_let_chain(guard) {
        return Ok(Expr {
            span: span_of(guard),
            kind: ExprKind::Unsupported(UnsupportedExpr::LetGuard),
        });
    }
    build_expr(context, scope, guard)
}

/// Whether `condition` is a `let`, or `&&`s with a `let` among their operands.
///
/// `syn` parses a `let`'s scrutinee above the precedence of `&&`, so `a && let p = b && c`
/// is `(a && (let p = b)) && c`: the chain leans left, and its links are the right operands
/// along it.
fn is_let_chain(condition: &syn::Expr) -> bool {
    match condition {
        syn::Expr::Let(_) => true,
        syn::Expr::Binary(binary) if matches!(binary.op, syn::BinOp::And(_)) => {
            matches!(&*binary.right, syn::Expr::Let(_)) || is_let_chain(&binary.left)
        }
        _ => false,
    }
}

fn push_condition_links(
    context: &mut LoadContext,
    scope: &ScopePath,
    condition: &syn::Expr,
    links: &mut Vec<Subcondition>,
) -> Result<()> {
    match condition {
        syn::Expr::Let(let_) => {
            prepare_const_args_in_pattern(context, scope, &let_.pat)?;
            links.push(Subcondition::Let {
                pat: Arc::new((*let_.pat).clone()),
                scrutinee: build_expr(context, scope, &let_.expr)?,
            });
        }
        syn::Expr::Binary(binary) if matches!(binary.op, syn::BinOp::And(_)) => {
            push_condition_links(context, scope, &binary.left, links)?;
            push_condition_links(context, scope, &binary.right, links)?;
        }
        condition => links.push(Subcondition::Bool(build_expr(context, scope, condition)?)),
    }
    Ok(())
}

/// Parse a macro's body once, so its arguments are scoped like any other expression.
///
/// Only the macros the interpreter implements natively are parsed. Analysis rejects every
/// other invocation without looking inside it, so its arguments never become expressions and
/// a scope in there is one nothing could enter -- and parsing every macro body in `core`
/// eagerly is far from free.
///
/// A body that does not parse as a comma-separated expression list leaves `arguments` unset;
/// analysis reports that, where the diagnostic is wanted.
fn build_macro(
    context: &mut LoadContext,
    scope_path: &ScopePath,
    mac: &syn::Macro,
) -> Result<ExprKind> {
    let arguments = if BUILTIN_MACROS.iter().any(|name| mac.path.is_ident(name)) {
        let parser = Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
        match parser.parse2(mac.tokens.clone()) {
            Ok(arguments) => Some(build_exprs(context, scope_path, &arguments)?),
            Err(_) => None,
        }
    } else {
        None
    };
    Ok(ExprKind::Macro {
        mac: Arc::new(mac.clone()),
        arguments,
    })
}

fn build_exprs(
    context: &mut LoadContext,
    scope_path: &ScopePath,
    exprs: &Punctuated<syn::Expr, syn::Token![,]>,
) -> Result<Vec<Expr>> {
    let mut built = Vec::with_capacity(exprs.len());
    for expr in exprs {
        built.push(build_expr(context, scope_path, expr)?);
    }
    Ok(built)
}

fn build_box_expr(
    context: &mut LoadContext,
    scope_path: &ScopePath,
    expr: &syn::Expr,
) -> Result<Box<Expr>> {
    Ok(Box::new(build_expr(context, scope_path, expr)?))
}

fn build_option_box_expr(
    context: &mut LoadContext,
    scope_path: &ScopePath,
    expr: Option<&syn::Expr>,
) -> Result<Option<Box<Expr>>> {
    expr.map(|expr| build_box_expr(context, scope_path, expr))
        .transpose()
}
