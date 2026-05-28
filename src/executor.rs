#![allow(clippy::single_match)]

use {
    crate::{
        binding::{Binding, BindingFrameKind},
        context::InterpreterContext,
        definitions::{EnumDefinition, FunctionDefinition, ModuleDefinition},
        error::OldErrorKind,
        method::{Method, MethodKind},
        name_resolver::{ResolvedPath, resolve_path},
        scope::{ScopePath, ScopePathComponent, UnnamedScopeId},
        type_::{FnType, Type},
        value::{BoolValue, EnumValue, FnValue, U32Value, UnitValue, Value},
    },
    anyhow::ensure,
    quote::ToTokens,
    std::{
        io::{Write, stdout},
        rc::Rc,
    },
    syn::{
        BinOp, Block, Expr, ExprBinary, ExprBlock, ExprCall, ExprIf, ExprLit, ExprMatch,
        ExprMethodCall, ExprPath, ItemFn, Macro, spanned::Spanned,
    },
    tracing::warn,
};

// TODO: pass function arguments
pub fn execute_function(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    function: &ItemFn,
) -> anyhow::Result<Box<dyn Value>> {
    // TODO: add arguments to context
    let new_scope_path = context.scopes.add(
        scope_path,
        ScopePathComponent::Function(function.sig.ident.clone()),
        &function.sig.ident,
    )?;
    context
        .binding_frames
        .push_frame(BindingFrameKind::Function, new_scope_path.clone());
    // TODO: add function arguments to new frame
    let result = execute_block_inner(context, &new_scope_path, &function.block);
    context.binding_frames.pop_frame()?;
    result
}

/// Execute a block without changing scope path or binding frames.
/// Assumes that the new binding frame for this block has already been added
/// and that scope path corresponds to this block.
fn execute_block_inner(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    block: &Block,
) -> anyhow::Result<Box<dyn Value>> {
    let items = block.stmts.iter().filter_map(|stmt| match stmt {
        syn::Stmt::Item(item) => Some(item),
        _ => None,
    });
    register_items(context, scope_path, items.clone())?;
    register_methods(context, scope_path, items)?;
    let mut iter = block.stmts.iter().peekable();
    while let Some(stmt) = iter.next() {
        let is_last = iter.peek().is_none();
        match stmt {
            syn::Stmt::Local(local) => match &local.pat {
                syn::Pat::Ident(pat_ident) => {
                    let init = local.init.as_ref().ok_or_else(|| {
                        OldErrorKind::Unsupported("non-initialized binding".into()).with_span(local)
                    })?;
                    let value = execute_expression(context, scope_path, &init.expr)?;
                    context
                        .binding_frames
                        .last_mut()?
                        .add_binding(Binding::new(pat_ident.ident.clone(), value));
                }
                pat => {
                    return Err(
                        OldErrorKind::Unsupported("non-ident binding pattern".into())
                            .with_span(pat)
                            .into(),
                    );
                }
            },
            syn::Stmt::Expr(expr, semi) => {
                let val = execute_expression(context, scope_path, expr)?;
                if is_last && semi.is_none() {
                    return Ok(val);
                }
            }
            syn::Stmt::Macro(stmt_macro) => {
                let val = execute_macro(context, scope_path, &stmt_macro.mac)?;
                if is_last && stmt_macro.semi_token.is_none() {
                    return Ok(val);
                }
            }
            // Handled in `register_items`.
            syn::Stmt::Item(_) => {}
        }
    }
    Ok(Box::new(UnitValue))
}

fn execute_macro(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    mac: &Macro,
) -> anyhow::Result<Box<dyn Value>> {
    if mac.path.is_ident("println") {
        let args = mac.parse_body_with(
            syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated,
        )?;
        if args.len() != 2 {
            return Err(OldErrorKind::Unsupported(
                "only `println!(\"{{}}\", x)` form is supported for now".into(),
            )
            .with_span(mac)
            .into());
        }
        let format_str = match &args[0] {
            Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(s),
                ..
            }) => s.value(),
            _ => {
                return Err(OldErrorKind::Unsupported(
                    "first argument to `println!` must be a string literal".into(),
                )
                .with_span(&args[0])
                .into());
            }
        };
        if format_str != "{}" {
            return Err(OldErrorKind::Unsupported(
                "only `\"{}\"` format string is supported for now".into(),
            )
            .with_span(&args[0])
            .into());
        }
        let value = execute_expression(context, scope_path, &args[1])?;
        let mut output = value.display();
        output.push('\n');
        if context.capture_stdout {
            context.stdout.extend_from_slice(output.as_bytes());
        } else {
            stdout().write_all(output.as_bytes())?;
            stdout().flush()?;
        }
    } else if mac.path.is_ident("assert_eq") {
        let args = mac.parse_body_with(
            syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated,
        )?;
        ensure!(args.len() == 2, "assert_eq! takes 2 arguments");
        let left = execute_expression(context, scope_path, &args[0])?;
        let right = execute_expression(context, scope_path, &args[1])?;
        ensure!(
            left.display() == right.display(),
            "assertion failed: `(left == right)`\n  left: `{}`\n right: `{}`",
            left.display(),
            right.display()
        );
    } else {
        return Err(OldErrorKind::Unsupported(format!(
            "macro `{}`",
            mac.path
                .get_ident()
                .map_or_else(|| "?".to_string(), |i| i.to_string())
        ))
        .with_span(&mac.path)
        .into());
    }
    Ok(Box::new(UnitValue))
}

fn execute_match_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_match: &ExprMatch,
) -> anyhow::Result<Box<dyn Value>> {
    let value = execute_expression(context, scope_path, &expr_match.expr)?;
    for arm in &expr_match.arms {
        let matched = match &arm.pat {
            syn::Pat::Wild(_) => true,
            syn::Pat::Path(pat_path)
                if pat_path.qself.is_none()
                    && let [
                        syn::PathSegment {
                            ident: type_name,
                            arguments: syn::PathArguments::None,
                        },
                        syn::PathSegment {
                            ident: variant_name,
                            arguments: syn::PathArguments::None,
                        },
                    ] = pat_path.path.segments.iter().collect::<Vec<_>>().as_slice() =>
            {
                value
                    .downcast_ref::<EnumValue>()
                    .is_some_and(|e| *type_name == e.type_name && *variant_name == e.variant)
            }
            _ => {
                return Err(OldErrorKind::Unsupported("match pattern".into())
                    .with_span(&arm.pat)
                    .into());
            }
        };
        if matched {
            return execute_expression(context, scope_path, &arm.body);
        }
    }
    Ok(Box::new(UnitValue))
}

fn execute_binary_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprBinary,
) -> anyhow::Result<Box<dyn Value>> {
    let left = execute_expression(context, scope_path, &expr.left)?;
    let right = execute_expression(context, scope_path, &expr.right)?;
    let op_name = match expr.op {
        BinOp::Add(_) => {
            if context.overflow_checks {
                "panicking_add"
            } else {
                "wrapping_add"
            }
        }
        BinOp::Sub(_) => {
            if context.overflow_checks {
                "panicking_sub"
            } else {
                "wrapping_sub"
            }
        }
        BinOp::BitOr(_) => "bitor",
        BinOp::BitAnd(_) => "bitand",
        BinOp::BitXor(_) => "bitxor",
        BinOp::Eq(_) => "eq",
        _ => {
            return Err(OldErrorKind::Unsupported("binary operation".into())
                .with_span(&expr.op)
                .into());
        }
    };
    let key = (left.type_(), op_name.to_string());

    // TODO: how to use scopes with methods?
    let default_scope_path = context.default_scope_path.clone();
    let method = context
        .scopes
        .get(&default_scope_path)?
        .methods
        .get(&key)
        .cloned()
        .filter(|m| m.arguments.len() == 1 && m.arguments[0] == right.type_());
    let Some(method) = method else {
        let op = expr.op.to_token_stream().to_string();
        let msg = format!(
            "binary operation `{}` {} `{}`",
            left.type_(),
            op,
            right.type_()
        );
        return Err(OldErrorKind::Unsupported(msg).with_span(expr).into());
    };
    let args = vec![left, right];
    match method.kind {
        crate::method::MethodKind::Normal(_item_fn) => {
            Err(OldErrorKind::Unsupported("non-builtin operator".into())
                .with_span(expr)
                .into())
        }
        crate::method::MethodKind::Builtin(f) => Ok(f(&args)),
    }
}

fn execute_block(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    block: &Block,
) -> anyhow::Result<Box<dyn Value>> {
    let new_scope_path = context.scopes.add_if_needed(
        scope_path,
        ScopePathComponent::Block(UnnamedScopeId::from_spanned(block)),
        block,
    )?;

    context
        .binding_frames
        .push_frame(BindingFrameKind::Block, new_scope_path.clone());
    let result = execute_block_inner(context, &new_scope_path, block);
    context.binding_frames.pop_frame()?;
    result
}

fn execute_block_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_block: &ExprBlock,
) -> anyhow::Result<Box<dyn Value>> {
    if let Some(label) = &expr_block.label {
        return Err(OldErrorKind::Unsupported("labeled blocks".into())
            .with_span(&label)
            .into());
    }
    if let Some(attr) = expr_block.attrs.first() {
        return Err(OldErrorKind::Unsupported("attributes on blocks".into())
            .with_span(attr)
            .into());
    }
    execute_block(context, scope_path, &expr_block.block)
}

fn execute_method_call(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_call: &ExprMethodCall,
) -> anyhow::Result<Box<dyn Value>> {
    let receiver = execute_expression(context, scope_path, &expr_call.receiver)?;
    let key = (receiver.type_(), expr_call.method.to_string());
    let default_scope_path = context.default_scope_path.clone();
    let Some(method) = context
        .scopes
        .get(&default_scope_path)?
        .methods
        .get(&key)
        .cloned()
    else {
        return Err(OldErrorKind::UnresolvedName(expr_call.method.to_string())
            .with_span(&expr_call.method)
            .into());
    };
    if method.arguments.len() != expr_call.args.iter().count() {
        return Err(OldErrorKind::InvalidNumberOfArguments {
            expected: method.arguments.len(),
            provided: expr_call.args.iter().count(),
        }
        .with_span(&expr_call.args)
        .into());
    }
    let mut args = vec![receiver];
    for (provided_arg, expected_arg) in expr_call.args.iter().zip(&method.arguments) {
        let value = execute_expression(context, scope_path, provided_arg)?;
        if &value.type_() != expected_arg {
            return Err(OldErrorKind::TypeMismatch {
                expected: expected_arg.clone(),
                provided: value.type_(),
            }
            .with_span(provided_arg)
            .into());
        }
        args.push(value);
    }
    match method.kind {
        MethodKind::Normal(item_fn) => {
            let Some(syn::FnArg::Receiver(receiver)) = item_fn.sig.inputs.first() else {
                return Err(OldErrorKind::Unsupported("method without receiver".into())
                    .with_span(expr_call)
                    .into());
            };
            let self_ident = proc_macro2::Ident::new("self", receiver.self_token.span);
            // TODO: fetch real scope path
            let new_scope_path = context.default_scope_path.clone();
            let bindings = context
                .binding_frames
                .push_frame(BindingFrameKind::Function, new_scope_path.clone());

            bindings.add_binding(Binding::new(self_ident, args.remove(0)));
            for (fn_arg, value) in item_fn
                .sig
                .inputs
                .iter()
                .filter(|a| matches!(a, syn::FnArg::Typed(_)))
                .zip(args)
            {
                if let syn::FnArg::Typed(pt) = fn_arg
                    && let syn::Pat::Ident(pi) = &*pt.pat
                {
                    bindings.add_binding(Binding::new(pi.ident.clone(), value));
                } else {
                    return Err(OldErrorKind::Unsupported("argument pattern type".into())
                        .with_span(fn_arg)
                        .into());
                }
            }

            // TODO: catch unwind?
            let result = execute_block_inner(context, &new_scope_path, &item_fn.block);
            context.binding_frames.pop_frame()?;
            result
        }
        MethodKind::Builtin(f) => Ok(f(&args)),
    }
}

fn execute_function_call(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_call: &ExprCall,
) -> anyhow::Result<Box<dyn Value>> {
    let value = execute_expression(context, scope_path, &expr_call.func)?;
    let function = value.downcast_ref::<FnValue>().ok_or_else(|| {
        OldErrorKind::ExpectedFunction {
            found: value.type_().to_string(),
        }
        .with_span(&expr_call.func.span())
    })?;
    let definition = &function.0;

    // Check the number of arguments.
    if expr_call.args.len() != definition.fn_type.arguments().len() {
        return Err(OldErrorKind::InvalidNumberOfArguments {
            expected: definition.fn_type.arguments().len(),
            provided: expr_call.args.iter().count(),
        }
        .with_span(&expr_call.args)
        .into());
    }

    // Evaluate arguments and check their types.
    let mut arguments = Vec::with_capacity(expr_call.args.len());
    for (provided_arg, expected_arg) in expr_call.args.iter().zip(definition.fn_type.arguments()) {
        let value = execute_expression(context, scope_path, provided_arg)?;
        if &value.type_() != expected_arg {
            return Err(OldErrorKind::TypeMismatch {
                expected: expected_arg.clone(),
                provided: value.type_(),
            }
            .with_span(provided_arg)
            .into());
        }
        arguments.push(value);
    }

    // Create scope and bindings.
    let new_scope_path = context.scopes.add_if_needed(
        &definition.scope,
        ScopePathComponent::Function(definition.ident().clone()),
        &definition.syn_item.span(),
    )?;
    let bindings = context
        .binding_frames
        .push_frame(BindingFrameKind::Function, new_scope_path.clone());

    let typed_args = definition
        .syn_item
        .sig
        .inputs
        .iter()
        .filter_map(|a| match a {
            syn::FnArg::Receiver(_) => None,
            syn::FnArg::Typed(ta) => Some(ta),
        });

    for (fn_arg, value) in typed_args.zip(arguments) {
        if let syn::Pat::Ident(pi) = &*fn_arg.pat {
            bindings.add_binding(Binding::new(pi.ident.clone(), value));
        } else {
            return Err(OldErrorKind::Unsupported("argument pattern type".into())
                .with_span(fn_arg)
                .into());
        }
    }

    let result = execute_block_inner(context, &new_scope_path, &definition.syn_item.block);

    context.binding_frames.pop_frame()?;
    result
}

fn handle_literal_expression(expr: &ExprLit) -> anyhow::Result<Box<dyn Value>> {
    match &expr.lit {
        syn::Lit::Str(lit_str) => Err(OldErrorKind::Unsupported("string literal".into())
            .with_span(lit_str)
            .into()),
        syn::Lit::ByteStr(lit_byte_str) => {
            Err(OldErrorKind::Unsupported("byte-string literal".into())
                .with_span(lit_byte_str)
                .into())
        }
        syn::Lit::CStr(lit_cstr) => Err(OldErrorKind::Unsupported("C string literal".into())
            .with_span(lit_cstr)
            .into()),
        syn::Lit::Byte(lit_byte) => Err(OldErrorKind::Unsupported("byte literal".into())
            .with_span(lit_byte)
            .into()),
        syn::Lit::Char(lit_char) => Err(OldErrorKind::Unsupported("char literal".into())
            .with_span(lit_char)
            .into()),
        syn::Lit::Int(lit_int) => match lit_int.suffix() {
            "u32" => {
                let v: u32 = lit_int
                    .base10_parse()
                    .map_err(|e| OldErrorKind::Other(e.to_string()).with_span(lit_int))?;
                Ok(Box::new(U32Value(v)))
            }
            unknown => Err(
                OldErrorKind::Unsupported(format!("literal suffix `{unknown}`"))
                    .with_span(lit_int)
                    .into(),
            ),
        },
        syn::Lit::Float(lit_float) => Err(OldErrorKind::Unsupported("float literal".into())
            .with_span(lit_float)
            .into()),
        syn::Lit::Bool(lit_bool) => Ok(Box::new(BoolValue(lit_bool.value))),
        syn::Lit::Verbatim(literal) => Err(OldErrorKind::Unsupported("verbatim literal".into())
            .with_span(literal)
            .into()),
        other => Err(OldErrorKind::Unsupported("literal kind".into())
            .with_span(other)
            .into()),
    }
}

fn execute_if_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_if: &ExprIf,
) -> anyhow::Result<Box<dyn Value>> {
    let condition = execute_expression(context, scope_path, &expr_if.cond)?;
    let Some(condition_value) = condition.downcast_ref::<BoolValue>() else {
        return Err(OldErrorKind::TypeMismatch {
            expected: Type::Bool,
            provided: condition.type_(),
        }
        .with_span(&expr_if.cond)
        .into());
    };
    let value = if condition_value.0 {
        let then_value = execute_block(context, scope_path, &expr_if.then_branch)?;
        if expr_if.else_branch.is_none() && then_value.type_() != Type::Unit {
            return Err(OldErrorKind::TypeMismatch {
                expected: Type::Unit,
                provided: then_value.type_(),
            }
            .with_span(&expr_if.then_branch)
            .into());
        }
        then_value
    } else if let Some((_, else_branch)) = &expr_if.else_branch {
        match else_branch.as_ref() {
            Expr::Block(expr_block) => execute_block(context, scope_path, &expr_block.block)?,
            Expr::If(expr_if) => execute_if_expression(context, scope_path, expr_if)?,
            _ => {
                return Err(OldErrorKind::Tokenizer.with_span(else_branch).into());
            }
        }
    } else {
        Box::new(UnitValue)
    };
    Ok(value)
}

fn execute_path_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_path: &ExprPath,
) -> anyhow::Result<Box<dyn Value>> {
    if expr_path.qself.is_some() {
        return Err(OldErrorKind::Unsupported("qualified paths".into())
            .with_span(expr_path)
            .into());
    }
    if expr_path.path.segments.len() == 1 {
        let segment = &expr_path.path.segments[0];
        if !matches!(segment.arguments, syn::PathArguments::None) {
            return Err(OldErrorKind::Unsupported("path arguments".into())
                .with_span(&segment.arguments)
                .into());
        }
        let ident = &segment.ident;

        // Start searching from the most recent frame.
        let mut frames = context.binding_frames.iter().rev();
        let binding = loop {
            let Some(frame) = frames.next() else {
                break None;
            };
            // Start searching from the most recent binding
            // (it matters for shadowed bindings).
            if let Some(binding) = frame.bindings().iter().rev().find(|b| b.ident() == ident) {
                break Some(binding);
            }
            // TODO: disallow using variables outside current functions, but allow consts.
            if frame.kind() == BindingFrameKind::Function {
                break None;
            }
        };
        if let Some(binding) = binding {
            return Ok(binding.value().clone_box());
        }
    }

    let resolved_path = resolve_path(context, scope_path, &expr_path.path)?;
    match resolved_path {
        ResolvedPath::Scope(scope_path) => {
            Err(OldErrorKind::ExpectedExpression {
                // TODO: pretty display, replace "module" with actual type of scope
                provided: format!("module {scope_path:?}"),
            }
            .with_span(&expr_path.path)
            .into())
        }
        ResolvedPath::Type { scope_path, type_ } => {
            Err(OldErrorKind::ExpectedExpression {
                // TODO: pretty display, replace "type" with actual kind of type (e.g. "enum")
                provided: format!("type {:?}::{}", scope_path, type_.ident),
            }
            .with_span(&expr_path.path)
            .into())
        }
        ResolvedPath::EnumValue {
            scope_path: _,
            type_,
            variant,
        } => Ok(Box::new(EnumValue {
            type_name: type_.ident.clone(),
            variant: variant.clone(),
        })),
        ResolvedPath::Function { definition } => Ok(Box::new(FnValue(definition))),
    }
}

fn execute_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &Expr,
) -> anyhow::Result<Box<dyn Value>> {
    match expr {
        Expr::Array(expr_array) => Err(OldErrorKind::Unsupported("array expression".into())
            .with_span(expr_array)
            .into()),
        Expr::Assign(expr_assign) => Err(OldErrorKind::Unsupported("assignment".into())
            .with_span(expr_assign)
            .into()),
        Expr::Async(expr_async) => Err(OldErrorKind::Unsupported("async block".into())
            .with_span(expr_async)
            .into()),
        Expr::Await(expr_await) => Err(OldErrorKind::Unsupported("await expression".into())
            .with_span(expr_await)
            .into()),
        Expr::Binary(expr_binary) => execute_binary_expression(context, scope_path, expr_binary),
        Expr::Block(expr_block) => execute_block_expression(context, scope_path, expr_block),
        Expr::Break(expr_break) => Err(OldErrorKind::Unsupported("break expression".into())
            .with_span(expr_break)
            .into()),
        Expr::MethodCall(expr_call) => execute_method_call(context, scope_path, expr_call),
        Expr::Call(expr_call) => execute_function_call(context, scope_path, expr_call),
        Expr::Cast(expr_cast) => Err(OldErrorKind::Unsupported("cast expression".into())
            .with_span(expr_cast)
            .into()),
        Expr::Closure(expr_closure) => Err(OldErrorKind::Unsupported("closure expression".into())
            .with_span(expr_closure)
            .into()),
        Expr::Const(expr_const) => Err(OldErrorKind::Unsupported("const block".into())
            .with_span(expr_const)
            .into()),
        Expr::Continue(expr_continue) => {
            Err(OldErrorKind::Unsupported("continue expression".into())
                .with_span(expr_continue)
                .into())
        }
        Expr::Field(expr_field) => Err(OldErrorKind::Unsupported("field access".into())
            .with_span(expr_field)
            .into()),
        Expr::ForLoop(expr_for_loop) => Err(OldErrorKind::Unsupported("for loop".into())
            .with_span(expr_for_loop)
            .into()),
        Expr::Group(expr_group) => Err(OldErrorKind::Unsupported("group expression".into())
            .with_span(expr_group)
            .into()),
        Expr::If(expr_if) => execute_if_expression(context, scope_path, expr_if),
        Expr::Index(expr_index) => Err(OldErrorKind::Unsupported("index expression".into())
            .with_span(expr_index)
            .into()),
        Expr::Infer(expr_infer) => Err(OldErrorKind::Unsupported("`_` placeholder".into())
            .with_span(expr_infer)
            .into()),
        Expr::Let(expr_let) => Err(OldErrorKind::Unsupported("`let` expression".into())
            .with_span(expr_let)
            .into()),
        Expr::Lit(expr_lit) => handle_literal_expression(expr_lit),
        Expr::Loop(expr_loop) => Err(OldErrorKind::Unsupported("loop expression".into())
            .with_span(expr_loop)
            .into()),
        Expr::Macro(expr_macro) => execute_macro(context, scope_path, &expr_macro.mac),
        Expr::Match(expr_match) => execute_match_expression(context, scope_path, expr_match),
        Expr::Paren(expr_paren) => {
            if !expr_paren.attrs.is_empty() {
                return Err(OldErrorKind::Unsupported(
                    "attributes on parenthesized expression".into(),
                )
                .with_span(expr_paren)
                .into());
            }
            execute_expression(context, scope_path, &expr_paren.expr)
        }
        Expr::Path(expr_path) => execute_path_expression(context, scope_path, expr_path),
        Expr::Range(expr_range) => Err(OldErrorKind::Unsupported("range expression".into())
            .with_span(expr_range)
            .into()),
        Expr::RawAddr(expr_raw_addr) => Err(OldErrorKind::Unsupported("raw address-of".into())
            .with_span(expr_raw_addr)
            .into()),
        Expr::Reference(expr_reference) => {
            Err(OldErrorKind::Unsupported("reference expression".into())
                .with_span(expr_reference)
                .into())
        }
        Expr::Repeat(expr_repeat) => Err(OldErrorKind::Unsupported("repeat expression".into())
            .with_span(expr_repeat)
            .into()),
        Expr::Return(expr_return) => Err(OldErrorKind::Unsupported("return expression".into())
            .with_span(expr_return)
            .into()),
        Expr::Struct(expr_struct) => Err(OldErrorKind::Unsupported("struct expression".into())
            .with_span(expr_struct)
            .into()),
        Expr::Try(expr_try) => Err(OldErrorKind::Unsupported("try `?` expression".into())
            .with_span(expr_try)
            .into()),
        Expr::TryBlock(expr_try_block) => Err(OldErrorKind::Unsupported("try block".into())
            .with_span(expr_try_block)
            .into()),
        Expr::Tuple(expr_tuple) => Err(OldErrorKind::Unsupported("tuple expression".into())
            .with_span(expr_tuple)
            .into()),
        Expr::Unary(expr_unary) => Err(OldErrorKind::Unsupported("unary expression".into())
            .with_span(expr_unary)
            .into()),
        Expr::Unsafe(expr_unsafe) => Err(OldErrorKind::Unsupported("unsafe block".into())
            .with_span(expr_unsafe)
            .into()),
        Expr::Verbatim(token_stream) => {
            Err(OldErrorKind::Unsupported("verbatim expression".into())
                .with_span(token_stream)
                .into())
        }
        Expr::While(expr_while) => Err(OldErrorKind::Unsupported("while loop".into())
            .with_span(expr_while)
            .into()),
        Expr::Yield(expr_yield) => Err(OldErrorKind::Unsupported("yield expression".into())
            .with_span(expr_yield)
            .into()),
        other => Err(
            OldErrorKind::Unsupported(format!("expression kind: {other:?}"))
                .with_span(other)
                .into(),
        ),
    }
}

fn syn_type_to_type(interpreter: &mut InterpreterContext, ty: &syn::Type) -> anyhow::Result<Type> {
    match ty {
        syn::Type::Path(tp) if tp.qself.is_none() && tp.path.segments.len() == 1 => {
            if tp.qself.is_some() {
                return Err(OldErrorKind::Unsupported("qualified type path".into())
                    .with_span(ty)
                    .into());
            }
            if tp.path.segments.len() != 1 {
                return Err(
                    OldErrorKind::Unsupported("type path with multiple segments".into())
                        .with_span(ty)
                        .into(),
                );
            }
            let segment = &tp.path.segments[0];
            if !segment.arguments.is_none() {
                return Err(OldErrorKind::Unsupported("type path with arguments".into())
                    .with_span(ty)
                    .into());
            }
            let type_name = segment.ident.to_string();
            let type_ = interpreter
                .types
                .get(&type_name)
                .ok_or_else(|| OldErrorKind::UnresolvedName(type_name).with_span(&segment.ident))?;
            Ok(type_.clone())
        }
        syn::Type::Tuple(tt) if tt.elems.is_empty() => Ok(Type::Unit),
        _ => Err(OldErrorKind::Unsupported("type".into())
            .with_span(ty)
            .into()),
    }
}

fn syn_return_type_to_type(
    interpreter: &mut InterpreterContext,
    output: &syn::ReturnType,
) -> anyhow::Result<Type> {
    match output {
        syn::ReturnType::Default => Ok(Type::Unit),
        syn::ReturnType::Type(_, ty) => syn_type_to_type(interpreter, ty),
    }
}

pub fn execute_module(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    items: &[syn::Item],
) -> anyhow::Result<()> {
    register_items(context, scope_path, items.iter())?;
    register_methods(context, scope_path, items.iter())?;
    Ok(())
}

pub fn register_items<'a>(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    items: impl Iterator<Item = &'a syn::Item>,
) -> anyhow::Result<()> {
    for item in items {
        match item {
            syn::Item::Enum(item_enum) => {
                let variants = item_enum
                    .variants
                    .iter()
                    .map(|v| {
                        if !matches!(v.fields, syn::Fields::Unit) {
                            return Err(OldErrorKind::Unsupported(
                                "enum variants with fields".into(),
                            )
                            .with_span(v)
                            .into());
                        }
                        Ok(v.ident.to_string())
                    })
                    .collect::<anyhow::Result<Vec<_>>>()?;
                context.scopes.get_mut(scope_path)?.type_namespace.add(
                    &item_enum.ident,
                    EnumDefinition {
                        ident: item_enum.ident.clone(),
                        syn_item: item_enum.clone(),
                        variants,
                    },
                )?;
            }
            syn::Item::Impl(_) => {} // Will be handled by `register_methods`
            syn::Item::Fn(_) => {}
            syn::Item::Mod(item_mod) => {
                context.scopes.get_mut(scope_path)?.type_namespace.add(
                    &item_mod.ident,
                    ModuleDefinition {
                        syn_item: item_mod.clone(),
                    },
                )?;
                let new_scope_path = context.scopes.add(
                    scope_path,
                    ScopePathComponent::Module(item_mod.ident.clone()),
                    &item_mod.ident,
                )?;

                if let Some((_brace, content)) = &item_mod.content {
                    execute_module(context, &new_scope_path, content)?;
                } else {
                    return Err(OldErrorKind::Unsupported("external module file".into())
                        .with_span(&item_mod)
                        .into());
                }
            }
            _ => {
                warn!(?item, "unsupported item");
            }
        }
    }
    Ok(())
}

pub fn register_methods<'a>(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    items: impl Iterator<Item = &'a syn::Item>,
) -> anyhow::Result<()> {
    for item in items {
        match item {
            syn::Item::Impl(item_impl) => {
                if !item_impl.generics.params.is_empty() {
                    return Err(OldErrorKind::Unsupported("generics".into())
                        .with_span(item_impl)
                        .into());
                }
                let receiver_type = syn_type_to_type(context, &item_impl.self_ty)?;
                for impl_item in &item_impl.items {
                    let syn::ImplItem::Fn(impl_item_fn) = impl_item else {
                        return Err(OldErrorKind::Unsupported("non-fn impl item".into())
                            .with_span(impl_item)
                            .into());
                    };
                    let first_arg = impl_item_fn.sig.inputs.first();
                    let Some(syn::FnArg::Receiver(receiver)) = first_arg else {
                        return Err(OldErrorKind::Unsupported("method without receiver".into())
                            .with_span(impl_item_fn)
                            .into());
                    };
                    if receiver.reference.is_some() || receiver.colon_token.is_some() {
                        return Err(OldErrorKind::Unsupported(
                            "only bare `self` receiver is supported".into(),
                        )
                        .with_span(receiver)
                        .into());
                    }
                    let item_fn = syn::ItemFn {
                        attrs: impl_item_fn.attrs.clone(),
                        vis: impl_item_fn.vis.clone(),
                        sig: impl_item_fn.sig.clone(),
                        block: Box::new(impl_item_fn.block.clone()),
                    };
                    let arguments = impl_item_fn
                        .sig
                        .inputs
                        .iter()
                        .filter_map(|arg| match arg {
                            syn::FnArg::Receiver(_) => None,
                            syn::FnArg::Typed(pt) => Some(syn_type_to_type(context, &pt.ty)),
                        })
                        .collect::<anyhow::Result<Vec<_>>>()?;
                    let return_type = syn_return_type_to_type(context, &impl_item_fn.sig.output)?;
                    let method = Method {
                        receiver_type: receiver_type.clone(),
                        name: impl_item_fn.sig.ident.clone(),
                        arguments,
                        return_type,
                        kind: MethodKind::Normal(Rc::new(item_fn)),
                    };

                    let default_scope_path = context.default_scope_path.clone();
                    context.scopes.get_mut(&default_scope_path)?.methods.insert(
                        (receiver_type.clone(), impl_item_fn.sig.ident.to_string()),
                        method,
                    );
                }
            }
            syn::Item::Fn(item_fn) => {
                let arguments = item_fn
                    .sig
                    .inputs
                    .iter()
                    .filter_map(|arg| match arg {
                        syn::FnArg::Typed(pt) => Some(syn_type_to_type(context, &pt.ty)),
                        _ => None,
                    })
                    .collect::<anyhow::Result<Vec<_>>>()?;
                let return_type = syn_return_type_to_type(context, &item_fn.sig.output)?;
                let function = FunctionDefinition {
                    syn_item: item_fn.clone(),
                    fn_type: FnType::new(arguments, return_type),
                    scope: scope_path.clone(),
                };
                context
                    .scopes
                    .get_mut(scope_path)?
                    .value_namespace
                    .add(&item_fn.sig.ident, function)?;
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use {
        crate::{Interpreter, executor::execute_block, source::SourceKind, span::parse_tokens},
        anyhow::Context,
    };

    #[test]
    fn check_scope_balance() -> anyhow::Result<()> {
        crate::tracing::init_for_test();
        let mut interpreter = Interpreter::new();

        let source_code = r#"
fn main() {
    let a = 1_u32;
    let b = 2_u32;
    println!("{}", a + b);
}"#;
        let source = interpreter
            .context
            .source_storage
            .add(SourceKind::UnnamedFragment, source_code.into())?;

        let tokens = parse_tokens(&source)?;
        let ast: syn::File =
            syn::parse2(tokens).map_err(|e| anyhow::anyhow!("parse error: {e}"))?;

        let main_fn = ast
            .items
            .iter()
            .find_map(|item| match item {
                syn::Item::Fn(f) if f.sig.ident == "main" => Some(f),
                _ => None,
            })
            .context("no `main` function found")?;

        let path = interpreter.context.default_scope_path.clone();
        execute_block(&mut interpreter.context, &path, &main_fn.block)?;
        Ok(())
    }
}
