//! The `Fn`/`FnMut`/`FnOnce` implementations of a function pointer.

use {
    super::{local::LocalInitValue, statement::Statement},
    crate::{
        Context, ErrorLevel, Result, ScopePath,
        definitions::{FunctionDefinition, Knowns},
        packages::Definitions,
        scope::UnnamedScopeId,
        scope_path::ScopePathComponent,
        scoped::ClosureSpans,
        type_::{FnType, Type},
        type_check::{
            ClosureKind, FunctionBody, LocalId, Pattern, SynFn,
            block::Block,
            expression::{
                CallExpression, Expression, ExpressionKind, LocalBindingValueExpression,
                UnaryExpression,
            },
            local::Local,
            resolver::create_self_local,
        },
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::sync::Arc,
    syn::{Ident, Token},
};

/// The redirect function that implements one of the `Fn` traits for a function pointer.
///
/// The compiler writes those impls, so there is no item in the source to resolve the trait
/// method to. The redirect is the whole implementation: it discards its `self` argument and
/// calls the function it holds -- `fn call_once(self: fn(A) -> R, a: A) -> R { self(a) }`.
///
/// One redirect per signature and trait, created on first use and memoized: nothing at this
/// point says which function a pointer holds, so every pointer with the same signature
/// shares the redirect that calls through its receiver.
pub fn fn_pointer_redirect_fn(
    definitions: Definitions<'_>,
    fn_type: &FnType,
    kind: ClosureKind,
    span: &Span,
) -> Result<FunctionDefinition> {
    let trait_path = kind.trait_path();
    let caches = definitions.package_caches(trait_path.parent_scope_path.package_id())?;
    // Held across the build so that two signatures cannot be given the same generated
    // scope path, and with it the same body. Nothing below reads this registry again.
    let mut redirects = caches.fn_pointer_redirects.lock();
    if let Some(definition) = redirects.get(&(fn_type.clone(), kind)) {
        return Ok(definition.clone());
    }
    // A generated scope is in no scope tree and nothing resolves a path in one: this path
    // only has to be the single key this redirect's body is cached under.
    let fn_scope_path = ScopePath::from(trait_path.clone()).join(ScopePathComponent::Closure(
        UnnamedScopeId::generated(redirects.len() as u32),
    ));
    let definition =
        FunctionDefinition::new_fn_pointer_call(fn_type, kind, fn_scope_path, span, definitions)?;

    let self_ident = Ident::new("self", span.clone());
    let self_local_id = LocalId::new(self_ident.clone());
    let self_type = definition
        .fn_type()
        .arguments()
        .first()
        .context(ErrorLevel::Detailed, "redirect has no receiver argument")?
        .clone();
    let mut locals = IndexMap::new();
    locals.insert(self_local_id.clone(), self_type.clone());
    let mut statements = vec![Statement::Local(Box::new(create_self_local(
        definitions,
        self_ident,
        self_local_id.clone(),
        self_type.clone(),
        span.clone(),
    )))];

    let mut arguments = Vec::new();
    for (position, argument_type) in fn_type.arguments().iter().enumerate() {
        let ident = Ident::new(&format!("arg{position}"), span.clone());
        let local_id = LocalId::new(ident.clone());
        locals.insert(local_id.clone(), argument_type.clone());
        statements.push(Statement::Local(Box::new(Local {
            pattern: Pattern::new_binding(
                local_id.clone(),
                argument_type.clone(),
                syn::PatIdent {
                    attrs: Vec::new(),
                    by_ref: None,
                    mutability: None,
                    ident,
                    subpat: None,
                },
                definitions,
            ),
            type_ascription: Some(argument_type.clone()),
            // Adjust index for the `self` argument.
            init_value: Some(LocalInitValue::Argument(position + 1)),
            diverge: None,
            span: span.clone(),
        })));
        arguments.push(Expression {
            kind: LocalBindingValueExpression {
                local_id,
                span: span.clone(),
            }
            .into(),
            type_: argument_type.clone(),
            span: span.clone(),
        });
    }

    let self_value = Expression {
        kind: LocalBindingValueExpression {
            local_id: self_local_id,
            span: span.clone(),
        }
        .into(),
        type_: self_type,
        span: span.clone(),
    };
    // `Fn` and `FnMut` take the pointer by reference, and only the pointer itself can be
    // called.
    let callable = match kind {
        ClosureKind::Fn | ClosureKind::FnMut => Expression {
            kind: UnaryExpression {
                base: Box::new(self_value),
                is_mutable_place: false,
                op: syn::UnOp::Deref(Token![*](span.clone())),
                span: span.clone(),
            }
            .into(),
            type_: Type::Fn(fn_type.clone()),
            span: span.clone(),
        },
        ClosureKind::FnOnce => self_value,
    };
    let call = Expression {
        kind: ExpressionKind::Call(CallExpression {
            callable: Box::new(callable),
            arguments,
            operation_span: span.clone(),
            has_implicit_receiver: false,
            span: span.clone(),
        }),
        type_: fn_type.return_type().clone(),
        span: span.clone(),
    };
    statements.push(Statement::Expr(Box::new(call), None));

    let spans = ClosureSpans {
        full: span.clone(),
        move_: None,
        or1_token: Token![|](span.clone()),
        or2_token: Token![|](span.clone()),
        arguments: span.clone(),
        return_type: span.clone(),
    };
    let body = FunctionBody::new(
        locals,
        fn_type.return_type().clone(),
        Block {
            close_brace: span.clone(),
            statements,
        },
        Knowns::EMPTY,
        SynFn::Closure(Arc::new(spans)),
    );
    caches
        .function_bodies
        .insert_or_keep(definition.fn_scope_path().clone(), body);
    redirects.insert((fn_type.clone(), kind), definition.clone());
    Ok(definition)
}
