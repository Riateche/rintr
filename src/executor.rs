#![allow(clippy::single_match)]

use {
    crate::{
        binding::{Binding, BindingFrameKind},
        context::InterpreterContext,
        definitions::{EnumDefinition, FunctionDefinition, ModuleDefinition},
        error::{Error, ErrorId, unsupported},
        method::{Method, MethodKind},
        name_resolver::{ResolvedPath, resolve_path},
        scope::{ScopePath, ScopePathComponent, UnnamedScopeId},
        struct_::{FieldsDefinitionKind, FieldsValueKind, StructDefinition, StructValue},
        trait_::{TraitDefinition, TraitImpl},
        type_::{FnType, Type},
        value::{DeferredDeref, EnumValue, FnValue, Ref, RefMut, Value, ValueBox},
    },
    anyhow::{Context, ensure},
    cadd::convert::IntoType,
    itertools::Itertools,
    proc_macro2::Span,
    std::{
        collections::{BTreeMap, HashMap},
        fmt::Display,
        rc::Rc,
        str::FromStr,
    },
    syn::{
        BinOp, Block, Expr, ExprAssign, ExprBinary, ExprBlock, ExprCall, ExprIf, ExprLit,
        ExprMatch, ExprMethodCall, ExprPath, ExprReference, ExprStruct, ExprUnary, Ident, ItemFn,
        Macro, spanned::Spanned,
    },
    tracing::warn,
};

// TODO: pass function arguments
pub fn execute_function(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    function: &ItemFn,
) -> anyhow::Result<ValueBox> {
    // TODO: add arguments to context
    let new_scope_path = context.scopes.add(
        scope_path,
        ScopePathComponent::Function((&function.sig.ident).into()),
        &function.sig.ident,
    )?;
    context
        .binding_frames
        .push_frame(BindingFrameKind::Function, new_scope_path.clone());
    // TODO: add function arguments to new frame
    let result = execute_block_inner(context, &new_scope_path, &function.block, Some(&Type::Unit));
    context.binding_frames.pop_frame()?;
    result
}

fn check_return_type(
    value: ValueBox,
    expected_return_type: Option<&Type>,
    expr: &impl Spanned,
) -> anyhow::Result<ValueBox> {
    if let Some(expected_return_type) = expected_return_type {
        let value_type = value.type_();
        if value_type != expected_return_type {
            return Err(Error::single(
                ErrorId::TypeMismatch,
                expr,
                format!(
                    "type mismatch: expected {}, provided {}",
                    expected_return_type.clone(),
                    value_type
                ),
                "type mismatch".into(),
            )
            .into());
        }
    }
    Ok(value)
}

/// Execute a block without changing scope path or binding frames.
/// Assumes that the new binding frame for this block has already been added
/// and that scope path corresponds to this block.
fn execute_block_inner(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    block: &Block,
    expected_return_type: Option<&Type>,
) -> anyhow::Result<ValueBox> {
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
                    let init = local
                        .init
                        .as_ref()
                        .ok_or_else(|| unsupported(local, "non-initialized binding"))?;
                    let value = execute_expression(context, scope_path, &init.expr)?;
                    context
                        .binding_frames
                        .last_mut()?
                        .add_binding(Binding::new(pat_ident.ident.clone(), value));
                }
                pat => {
                    return Err(unsupported(pat, "non-ident binding pattern").into());
                }
            },
            syn::Stmt::Expr(expr, semi) => {
                let val = execute_expression(context, scope_path, expr)?;
                if is_last && semi.is_none() {
                    return check_return_type(val, expected_return_type, expr);
                }
            }
            syn::Stmt::Macro(stmt_macro) => {
                let val = execute_macro(context, scope_path, &stmt_macro.mac)?;
                if is_last && stmt_macro.semi_token.is_none() {
                    return check_return_type(val, expected_return_type, stmt_macro);
                }
            }
            // Handled in `register_items`.
            syn::Stmt::Item(_) => {}
        }
    }
    check_return_type(ValueBox::new(()), expected_return_type, block)
}

fn execute_macro(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    mac: &Macro,
) -> anyhow::Result<ValueBox> {
    if mac.path.is_ident("println") {
        let args = mac.parse_body_with(
            syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated,
        )?;
        if args.len() != 2 {
            return Err(
                unsupported(mac, "only `println!(\"{}\", x)` form is supported for now").into(),
            );
        }
        let format_str = match &args[0] {
            Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(s),
                ..
            }) => s.value(),
            _ => {
                return Err(unsupported(
                    &args[0],
                    "first argument to `println!` must be a string literal",
                )
                .into());
            }
        };
        if format_str != "{}" {
            return Err(
                unsupported(&args[0], "only `\"{}\"` format string is supported for now").into(),
            );
        }
        let value = execute_expression(context, scope_path, &args[1])?;
        let mut output = value.display()?;
        output.push('\n');
        context.print_to_stdout(output)?;
    } else if mac.path.is_ident("assert_eq") {
        let args = mac.parse_body_with(
            syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated,
        )?;
        ensure!(args.len() == 2, "assert_eq! takes 2 arguments");
        let left = execute_expression(context, scope_path, &args[0])?;
        let right = execute_expression(context, scope_path, &args[1])?;
        ensure!(
            left.display()? == right.display()?,
            "assertion failed: `(left == right)`\n  left: `{}`\n right: `{}`",
            left.display()?,
            right.display()?,
        );
    } else if mac.path.is_ident("assert") {
        let args = mac.parse_body_with(
            syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated,
        )?;
        ensure!(args.len() == 1, "assert_eq! takes 1 argument");
        let value = execute_expression(context, scope_path, &args[0])?;
        let value = value
            .with(&args[0], |v| v.downcast_ref::<bool>().copied())?
            .context("assert expected bool")?;
        ensure!(value, "assertion failed");
    } else {
        let name = mac
            .path
            .get_ident()
            .map_or_else(|| "?".to_string(), |i| i.to_string());
        return Err(unsupported(&mac.path, &format!("macro `{name}`")).into());
    }
    Ok(ValueBox::new(()))
}

fn execute_match_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_match: &ExprMatch,
) -> anyhow::Result<ValueBox> {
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
                value.with(&expr_match.expr, |value| {
                    value
                        .downcast_ref::<EnumValue>()
                        .is_some_and(|e| *type_name == e.type_.ident && *variant_name == e.variant)
                })?
            }
            _ => {
                return Err(unsupported(&arm.pat, "match pattern").into());
            }
        };
        if matched {
            return execute_expression(context, scope_path, &arm.body);
        }
    }
    Ok(ValueBox::new(()))
}

fn execute_binary_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprBinary,
) -> anyhow::Result<ValueBox> {
    let left = execute_expression(context, scope_path, &expr.left)?;
    let right = execute_expression(context, scope_path, &expr.right)?;
    let (trait_path, method_name, take_ref) = match expr.op {
        BinOp::Add(_) => (&context.well_known_traits.add, "add", false),
        BinOp::Sub(_) => (&context.well_known_traits.sub, "sub", false),
        BinOp::Mul(_) => (&context.well_known_traits.mul, "mul", false),
        BinOp::Div(_) => (&context.well_known_traits.div, "div", false),
        BinOp::Rem(_) => (&context.well_known_traits.rem, "rem", false),
        BinOp::BitXor(_) => (&context.well_known_traits.bit_xor, "bitxor", false),
        BinOp::BitAnd(_) => (&context.well_known_traits.bit_and, "bitand", false),
        BinOp::BitOr(_) => (&context.well_known_traits.bit_or, "bitor", false),
        BinOp::Shl(_) => (&context.well_known_traits.shl, "shl", false),
        BinOp::Shr(_) => (&context.well_known_traits.shr, "shr", false),
        BinOp::Eq(_) => (&context.well_known_traits.partial_eq, "eq", true),
        BinOp::Ne(_) => (&context.well_known_traits.partial_eq, "ne", true),
        BinOp::Lt(_) => (&context.well_known_traits.partial_ord, "lt", true),
        BinOp::Le(_) => (&context.well_known_traits.partial_ord, "le", true),
        BinOp::Ge(_) => (&context.well_known_traits.partial_ord, "ge", true),
        BinOp::Gt(_) => (&context.well_known_traits.partial_ord, "gt", true),
        BinOp::AddAssign(_) => (&context.well_known_traits.add_assign, "add_assign", false),
        BinOp::SubAssign(_) => (&context.well_known_traits.sub_assign, "sub_assign", false),
        BinOp::MulAssign(_) => (&context.well_known_traits.mul_assign, "mul_assign", false),
        BinOp::DivAssign(_) => (&context.well_known_traits.div_assign, "div_assign", false),
        BinOp::RemAssign(_) => (&context.well_known_traits.rem_assign, "rem_assign", false),
        BinOp::BitXorAssign(_) => (
            &context.well_known_traits.bit_xor_assign,
            "bitxor_assign",
            false,
        ),
        BinOp::BitAndAssign(_) => (
            &context.well_known_traits.bit_and_assign,
            "bitand_assign",
            false,
        ),
        BinOp::BitOrAssign(_) => (
            &context.well_known_traits.bit_or_assign,
            "bitor_assign",
            false,
        ),
        BinOp::ShlAssign(_) => (&context.well_known_traits.shl_assign, "shl_assign", false),
        BinOp::ShrAssign(_) => (&context.well_known_traits.shr_assign, "shr_assign", false),
        BinOp::And(_) | BinOp::Or(_) => {
            return Err(unsupported(&expr.op, "logical operator").into());
        }
        _ => {
            return Err(unsupported(&expr.op, "binary operation").into());
        }
    };
    let trait_path = trait_path.clone();

    let self_type = left.type_().clone();
    let left_arg_value = if take_ref {
        ValueBox::new(Ref::new(&expr.left, &left)?)
    } else {
        left
    };

    let right_arg_value = if take_ref {
        ValueBox::new(Ref::new(&expr.right, &right)?)
    } else {
        right
    };

    let package = context
        .packages
        .get(scope_path.package_id())
        .with_context(|| format!("unknown package {:?}", scope_path.package_id()))?;
    let trait_impl = package
        .trait_impls
        .get(&self_type)
        .into_iter()
        .flatten()
        .find(|impl_| {
            // TODO: also check that the trait's generic parameter in the impl
            // matches `right.type_()`. For now, as a substitute for generic paramter check,
            // we check the method's argument type.
            impl_.trait_.parent_scope_path == trait_path.parent_scope_path
                && impl_.trait_.syn_item.ident == trait_path.ident
                && impl_.methods.iter().any(|m| {
                    m.name == method_name
                        && m.arguments
                            .get(1)
                            .is_some_and(|arg| arg == right_arg_value.type_())
                })
        });
    let Some(trait_impl) = trait_impl else {
        return Err(Error::single(
            ErrorId::MissingOperatorTraitImplementation,
            &expr.op,
            format!(
                "trait `{}` is not implemented for `{}`",
                trait_path.ident, self_type
            ),
            "unsupported operator".into(),
        )
        .into());
    };
    // Missing method here is an internal error because normally we'll validate the impl
    // before adding it to `package.trait_impls`. It's not implemented right now though.
    let method = trait_impl
        .methods
        .iter()
        .find(|m| m.name == method_name)
        .with_context(|| {
            format!(
                "missing method {:?} in well known trait {:?}",
                method_name, trait_path.ident
            )
        })?
        .clone();

    let args = vec![
        (expr.left.span(), left_arg_value),
        (expr.right.span(), right_arg_value),
    ];
    call_method(context, expr, &method, args)
}

fn execute_unary_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprUnary,
) -> anyhow::Result<ValueBox> {
    let source_expr = execute_expression(context, scope_path, &expr.expr)?;
    if matches!(expr.op, syn::UnOp::Deref(_)) {
        return Ok(ValueBox::new(DeferredDeref::new(source_expr)));
    }

    let (trait_path, method_name) = match expr.op {
        syn::UnOp::Deref(_) => unreachable!(),
        syn::UnOp::Not(_) => (&context.well_known_traits.not, "not"),
        syn::UnOp::Neg(_) => (&context.well_known_traits.neg, "neg"),
        _ => {
            return Err(unsupported(&expr.op, "binary operation").into());
        }
    };
    let trait_path = trait_path.clone();

    let package = context
        .packages
        .get(scope_path.package_id())
        .with_context(|| format!("unknown package {:?}", scope_path.package_id()))?;
    let trait_impl = package
        .trait_impls
        .get(source_expr.type_())
        .into_iter()
        .flatten()
        .find(|impl_| {
            impl_.trait_.parent_scope_path == trait_path.parent_scope_path
                && impl_.trait_.syn_item.ident == trait_path.ident
        });
    let Some(trait_impl) = trait_impl else {
        return Err(Error::single(
            ErrorId::MissingOperatorTraitImplementation,
            &expr.op,
            format!(
                "trait `{}` is not implemented for `{}`",
                trait_path.ident,
                source_expr.type_()
            ),
            "unsupported operator".into(),
        )
        .into());
    };
    // Missing method here is an internal error because normally we'll validate the impl
    // before adding it to `package.trait_impls`. It's not implemented right now though.
    let method = trait_impl
        .methods
        .iter()
        .find(|m| m.name == method_name)
        .with_context(|| {
            format!(
                "missing method {:?} in well known trait {:?}",
                method_name, trait_path.ident
            )
        })?;

    let args = vec![(expr.expr.span(), source_expr)];
    match &method.kind {
        crate::method::MethodKind::Normal(_item_fn) => {
            Err(unsupported(expr, "non-builtin operator").into())
        }
        crate::method::MethodKind::Builtin(f) => f(&args),
    }
}

fn execute_block(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    block: &Block,
) -> anyhow::Result<ValueBox> {
    let new_scope_path = context.scopes.add_if_needed(
        scope_path,
        ScopePathComponent::Block(UnnamedScopeId::from_spanned(block)),
        block,
    )?;

    context
        .binding_frames
        .push_frame(BindingFrameKind::Block, new_scope_path.clone());
    let result = execute_block_inner(context, &new_scope_path, block, None);
    context.binding_frames.pop_frame()?;
    result
}

fn execute_block_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_block: &ExprBlock,
) -> anyhow::Result<ValueBox> {
    if let Some(label) = &expr_block.label {
        return Err(unsupported(&label, "labeled blocks").into());
    }
    if let Some(attr) = expr_block.attrs.first() {
        return Err(unsupported(attr, "attributes on blocks").into());
    }
    execute_block(context, scope_path, &expr_block.block)
}

fn find_matching_method(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    receiver_type: Type,
    method_name: &Ident,
    mut diagnostics_methods: Option<&mut Vec<(Method, String)>>,
) -> anyhow::Result<Option<Method>> {
    let key = (receiver_type.clone(), method_name.to_string());
    // TODO: select package that own the receiver type instead.
    let package = context
        .packages
        .get(scope_path.package_id())
        .with_context(|| format!("unknown package {:?}", scope_path.package_id()))?;
    if let Some(method) = package.methods.get(&key) {
        if !method.has_receiver_argument {
            if let Some(diagnostics_methods) = &mut diagnostics_methods {
                diagnostics_methods.push((
                    method.clone(),
                    "this is an associated function, not a method".into(),
                ));
            }
        } else {
            // TODO: verify receiver type.
            return Ok(Some(method.clone()));
        }
    }

    // TODO: check trait impls in all packages (or in packages that own all traits that are currently in scope).
    if let Some(trait_impls) = package.trait_impls.get(&receiver_type) {
        for trait_impl in trait_impls {
            // TODO: check that trait impl bounds are satisfied and trait is in scope.
            for method in &trait_impl.methods {
                if &method.name == method_name {
                    if !method.has_receiver_argument {
                        if let Some(diagnostics_methods) = &mut diagnostics_methods {
                            diagnostics_methods.push((
                                method.clone(),
                                "this is an associated function, not a method".into(),
                            ));
                        }
                    } else {
                        // TODO: verify receiver type.
                        return Ok(Some(method.clone()));
                    }
                }
            }
        }
    }
    Ok(None)
}

fn call_method(
    context: &mut InterpreterContext,
    span: &impl Spanned,
    method: &Method,
    mut args: Vec<(Span, ValueBox)>,
) -> anyhow::Result<ValueBox> {
    if method.arguments.len() != args.len() {
        return Err(Error::single(
            ErrorId::InvalidNumberOfArguments,
            span,
            format!(
                "invalid number of arguments: expected {}, provided {}",
                method.arguments.len(),
                args.len(),
            ),
            "invalid number of arguments".into(),
        )
        .into());
    }
    for ((provided_arg_span, provided_arg), expected_arg_type) in args.iter().zip(&method.arguments)
    {
        if provided_arg.type_() != expected_arg_type {
            return Err(Error::single(
                ErrorId::TypeMismatch,
                provided_arg_span,
                format!(
                    "type mismatch: expected {}, provided {}",
                    expected_arg_type,
                    provided_arg.type_()
                ),
                "type mismatch".into(),
            )
            .into());
        }
    }
    match &method.kind {
        MethodKind::Normal(item_fn) => {
            let Some(syn::FnArg::Receiver(receiver)) = item_fn.sig.inputs.first() else {
                return Err(unsupported(span, "method without receiver").into());
            };
            let self_ident = proc_macro2::Ident::new("self", receiver.self_token.span);
            // TODO: fetch real scope path
            let new_scope_path = context.default_scope_path.clone();
            let bindings = context
                .binding_frames
                .push_frame(BindingFrameKind::Function, new_scope_path.clone());

            bindings.add_binding(Binding::new(self_ident, args.remove(0).1));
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
                    bindings.add_binding(Binding::new(pi.ident.clone(), value.1));
                } else {
                    return Err(unsupported(fn_arg, "argument pattern type").into());
                }
            }

            // TODO: catch unwind?
            let result = execute_block_inner(
                context,
                &new_scope_path,
                &item_fn.block,
                Some(&method.return_type),
            );
            context.binding_frames.pop_frame()?;
            result
        }
        MethodKind::Builtin(f) => f(&args),
    }
}

fn execute_method_call(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_call: &ExprMethodCall,
) -> anyhow::Result<ValueBox> {
    let receiver = execute_expression(context, scope_path, &expr_call.receiver)?;

    let Some(method) = find_matching_method(
        context,
        scope_path,
        receiver.type_().clone(),
        &expr_call.method,
        None,
    )?
    else {
        let mut diagnostics_methods = Vec::new();
        let second_output = find_matching_method(
            context,
            scope_path,
            receiver.type_().clone(),
            &expr_call.method,
            Some(&mut diagnostics_methods),
        )?;
        ensure!(
            second_output.is_none(),
            "same find operation should return None again"
        );
        let mut error = Error::single(
            ErrorId::UnresolvedName,
            &expr_call.method,
            format!(
                "no method `{}` found for {} in the current scope",
                expr_call.method,
                receiver.type_()
            ),
            "unresolved name".into(),
        );
        for (method, text) in diagnostics_methods {
            error = error.with_detail(&method.name, text);
        }
        return Err(error.into());
    };

    if method.arguments_excluding_receiver().len() != expr_call.args.len() {
        return Err(Error::single(
            ErrorId::InvalidNumberOfArguments,
            expr_call,
            format!(
                "invalid number of arguments: expected {}, provided {}",
                method.arguments_excluding_receiver().len(),
                expr_call.args.len()
            ),
            "invalid number of arguments".into(),
        )
        .into());
    }

    // TODO: actual receiver autoref/deref rules are more complicated.
    let receiver_type = method.receiver_type().context("missing receiver type")?;
    let receiver_value = match receiver_type {
        _ if receiver_type == receiver.type_() => receiver,
        Type::Ref { target } if &**target == receiver.type_() => {
            ValueBox::new(Ref::new(&expr_call.receiver, &receiver)?)
        }
        Type::RefMut { target } if &**target == receiver.type_() => {
            ValueBox::new(RefMut::new(&expr_call.receiver, &receiver)?)
        }
        _ => return Err(unsupported(&expr_call.receiver, "receiver type").into()),
    };

    let mut args = vec![(expr_call.receiver.span(), receiver_value)];
    for (provided_arg, expected_arg_type) in expr_call
        .args
        .iter()
        .zip(method.arguments_excluding_receiver())
    {
        let value = execute_expression(context, scope_path, provided_arg)?;
        if value.type_() != expected_arg_type {
            return Err(Error::single(
                ErrorId::TypeMismatch,
                provided_arg,
                format!(
                    "type mismatch: expected {}, provided {}",
                    expected_arg_type,
                    value.type_()
                ),
                "type mismatch".into(),
            )
            .into());
        }
        args.push((provided_arg.span(), value));
    }

    call_method(context, expr_call, &method, args)
}

fn execute_function_call(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_call: &ExprCall,
) -> anyhow::Result<ValueBox> {
    let value = execute_expression(context, scope_path, &expr_call.func)?;
    let definition = value.with(&expr_call.func, |value| {
        let function = value.downcast_ref::<FnValue>().ok_or_else(|| {
            Error::single(
                ErrorId::ExpectedFunction,
                &expr_call.func,
                format!("expected function, found {}", value.type_()),
                "not a function".into(),
            )
        })?;
        anyhow::Ok(function.0.clone())
    })??;

    // Check the number of arguments.
    if expr_call.args.len() != definition.fn_type.arguments().len() {
        return Err(Error::single(
            ErrorId::InvalidNumberOfArguments,
            &expr_call,
            format!(
                "invalid number of arguments: expected {}, provided {}",
                definition.fn_type.arguments().len(),
                expr_call.args.iter().count()
            ),
            "wrong number of arguments".into(),
        )
        .into());
    }

    // Evaluate arguments and check their types.
    let mut arguments = Vec::with_capacity(expr_call.args.len());
    for (provided_arg, expected_arg) in expr_call.args.iter().zip(definition.fn_type.arguments()) {
        let value = execute_expression(context, scope_path, provided_arg)?;
        if value.type_() != expected_arg {
            return Err(Error::single(
                ErrorId::TypeMismatch,
                provided_arg,
                format!(
                    "type mismatch: expected {}, provided {}",
                    expected_arg.clone(),
                    value.type_()
                ),
                "type mismatch".into(),
            )
            .into());
        }
        arguments.push(value);
    }

    // Create scope and bindings.
    let new_scope_path = context.scopes.add_if_needed(
        &definition.scope,
        ScopePathComponent::Function(definition.ident().into()),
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
            return Err(unsupported(fn_arg, "argument pattern type").into());
        }
    }

    let result = execute_block_inner(
        context,
        &new_scope_path,
        &definition.syn_item.block,
        Some(definition.fn_type.return_type()),
    );

    context.binding_frames.pop_frame()?;
    result
}

fn handle_int_literal<T>(lit_int: &syn::LitInt) -> anyhow::Result<ValueBox>
where
    T: FromStr + Value + Display + Clone + 'static,
    <T as FromStr>::Err: Display,
{
    let v: T = lit_int.base10_parse().map_err(|error| {
        Error::single(
            ErrorId::InvalidLiteral,
            lit_int,
            error.to_string(),
            "parse error".into(),
        )
    })?;
    Ok(ValueBox::new(v))
}

fn handle_float_literal<T>(lit_float: &syn::LitFloat) -> anyhow::Result<ValueBox>
where
    T: FromStr + Value + Display + Clone + 'static,
    <T as FromStr>::Err: Display,
{
    let v: T = lit_float.base10_parse().map_err(|error| {
        Error::single(
            ErrorId::InvalidLiteral,
            lit_float,
            error.to_string(),
            "parse error".into(),
        )
    })?;
    Ok(ValueBox::new(v))
}

fn handle_literal_expression(expr: &ExprLit) -> anyhow::Result<ValueBox> {
    match &expr.lit {
        syn::Lit::Str(lit_str) => Err(unsupported(lit_str, "string literal").into()),
        syn::Lit::ByteStr(lit_byte_str) => {
            Err(unsupported(lit_byte_str, "byte-string literal").into())
        }
        syn::Lit::CStr(lit_cstr) => Err(unsupported(lit_cstr, "C string literal").into()),
        syn::Lit::Byte(lit_byte) => Err(unsupported(lit_byte, "byte literal").into()),
        syn::Lit::Char(lit_char) => Ok(ValueBox::new(lit_char.value())),
        syn::Lit::Int(lit_int) => match lit_int.suffix() {
            "i8" => handle_int_literal::<i8>(lit_int),
            "i16" => handle_int_literal::<i16>(lit_int),
            "i32" => handle_int_literal::<i32>(lit_int),
            "i64" => handle_int_literal::<i64>(lit_int),
            "i128" => handle_int_literal::<i128>(lit_int),
            "isize" => handle_int_literal::<isize>(lit_int),
            "u8" => handle_int_literal::<u8>(lit_int),
            "u16" => handle_int_literal::<u16>(lit_int),
            "u32" => handle_int_literal::<u32>(lit_int),
            "u64" => handle_int_literal::<u64>(lit_int),
            "u128" => handle_int_literal::<u128>(lit_int),
            "usize" => handle_int_literal::<usize>(lit_int),
            unknown => Err(unsupported(lit_int, &format!("literal suffix `{unknown}`")).into()),
        },
        syn::Lit::Float(lit_float) => match lit_float.suffix() {
            "f32" => handle_float_literal::<f32>(lit_float),
            "f64" => handle_float_literal::<f64>(lit_float),
            unknown => Err(unsupported(lit_float, &format!("literal suffix `{unknown}`")).into()),
        },
        syn::Lit::Bool(lit_bool) => Ok(ValueBox::new(lit_bool.value)),
        syn::Lit::Verbatim(literal) => Err(unsupported(literal, "verbatim literal").into()),
        other => Err(unsupported(other, "literal kind").into()),
    }
}

fn execute_if_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_if: &ExprIf,
) -> anyhow::Result<ValueBox> {
    let condition = execute_expression(context, scope_path, &expr_if.cond)?;
    let Some(condition_value) =
        condition.with(&expr_if.cond, |value| value.downcast_ref::<bool>().copied())?
    else {
        return Err(Error::single(
            ErrorId::TypeMismatch,
            &expr_if.cond,
            format!(
                "type mismatch: expected {}, provided {}",
                Type::Bool,
                condition.type_()
            ),
            "type mismatch".into(),
        )
        .into());
    };
    let value = if condition_value {
        let then_value = execute_block(context, scope_path, &expr_if.then_branch)?;
        if expr_if.else_branch.is_none() && then_value.type_() != &Type::Unit {
            return Err(Error::single(
                ErrorId::TypeMismatch,
                &expr_if.then_branch,
                format!(
                    "type mismatch: expected {}, provided {}",
                    Type::Unit,
                    then_value.type_()
                ),
                "type mismatch".into(),
            )
            .into());
        }
        then_value
    } else if let Some((_, else_branch)) = &expr_if.else_branch {
        match else_branch.as_ref() {
            Expr::Block(expr_block) => execute_block(context, scope_path, &expr_block.block)?,
            Expr::If(expr_if) => execute_if_expression(context, scope_path, expr_if)?,
            _ => {
                return Err(Error::single(
                    ErrorId::Tokenizer,
                    else_branch,
                    "syntax error".into(),
                    "syntax error".into(),
                )
                .into());
            }
        }
    } else {
        ValueBox::new(())
    };
    Ok(value)
}

fn execute_path_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr_path: &ExprPath,
) -> anyhow::Result<ValueBox> {
    if expr_path.qself.is_some() {
        return Err(unsupported(expr_path, "qualified paths").into());
    }
    if expr_path.path.segments.len() == 1 {
        let segment = &expr_path.path.segments[0];
        if !matches!(segment.arguments, syn::PathArguments::None) {
            return Err(unsupported(&segment.arguments, "path arguments").into());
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
            // TODO: handle place expressions and move semantics
            return Ok(binding.value().clone_handle());
        }
    }

    let resolved_path = resolve_path(context, scope_path, &expr_path.path)?;
    match resolved_path {
        ResolvedPath::Scope(scope_path) => {
            // TODO: pretty display, replace "module" with actual type of scope
            Err(Error::single(
                ErrorId::ExpectedExpression,
                &expr_path.path,
                format!("expected expression, provided module {scope_path:?}"),
                "expected expression".into(),
            )
            .into())
        }
        ResolvedPath::Type { type_, .. } => {
            // TODO: pretty display, replace "type" with actual kind of type (e.g. "enum")
            Err(Error::single(
                ErrorId::ExpectedExpression,
                &expr_path.path,
                format!("expected expression, provided {}", type_),
                "expected expression".into(),
            )
            .into())
        }
        ResolvedPath::Trait(trait_) => Err(Error::single(
            ErrorId::ExpectedExpression,
            &expr_path.path,
            format!(
                "expected expression, provided trait {}",
                trait_.syn_item.ident
            ),
            "expected expression".into(),
        )
        .into()),
        ResolvedPath::EnumVariant {
            scope_path: _,
            type_,
            variant,
        } => Ok(ValueBox::new(EnumValue {
            type_: type_.clone(),
            variant: variant.clone(),
        })),
        ResolvedPath::Function { definition } => Ok(ValueBox::new(FnValue(definition))),
    }
}

fn execute_reference_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprReference,
) -> anyhow::Result<ValueBox> {
    let target = execute_expression(context, scope_path, &expr.expr)?;
    if expr.mutability.is_some() {
        Ok(ValueBox::new(RefMut::new(&expr.expr, &target)?))
    } else {
        Ok(ValueBox::new(Ref::new(&expr.expr, &target)?))
    }
}

fn execute_assign_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprAssign,
) -> anyhow::Result<ValueBox> {
    // Right side is evaluated before left side.
    let right = execute_expression(context, scope_path, &expr.right)?.into_inner(&expr.right)?;
    let left = execute_expression(context, scope_path, &expr.left)?;
    let mut left_lock = left.borrow_mut().map_err(|err| err.with_span(&expr.left))?;
    if let Some(deferred) = left_lock.downcast_mut::<DeferredDeref>() {
        deferred.with_deref_mut(&expr.left, true, |left| {
            *left = right;
        })?;
    } else {
        // TODO: validate place expression.
        *left_lock = right;
    }

    Ok(ValueBox::new(()))
}

fn missing_fields_error_text<T: Display>(missing: &[T]) -> String {
    if missing.len() > 3 {
        let first_three = format!("`{}`", missing[..3].iter().format(", "));
        format!(
            "fields {} and {} other field{}",
            first_three,
            missing.len() - 3,
            (missing.len() - 3) > 1
        )
    } else if missing.len() > 1 {
        let except_last = format!("`{}`", missing[..missing.len() - 1].iter().format(", "));
        format!("fields {} and {}", except_last, missing.last().unwrap())
    } else {
        format!("field `{}`", missing[0])
    }
}

fn execute_struct_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprStruct,
) -> anyhow::Result<ValueBox> {
    if let Some(qself) = &expr.qself {
        return Err(unsupported(qself, "qualified type path").into());
    }
    let path = resolve_path(context, scope_path, &expr.path)?;
    let struct_ = match path {
        ResolvedPath::Type {
            type_: Type::Struct(struct_),
            ..
        } => struct_.clone(),
        _ => {
            return Err(Error::single(
                ErrorId::ExpectedStructLike,
                &expr.path,
                format!(
                    "expected struct, variant or union type, found {}",
                    path.description_for_error()
                ),
                "not a struct, variant or union type".into(),
            )
            .into());
        }
    };
    let fields = match struct_.fields() {
        FieldsDefinitionKind::Named {
            by_name: field_definitions,
            ..
        } => {
            let mut values = HashMap::new();
            for field in &expr.fields {
                match &field.member {
                    syn::Member::Named(ident) => {
                        let ident_str = ident.into();
                        let Some(field_definition) = field_definitions.get(&ident_str) else {
                            return Err(Error::single(
                                ErrorId::NoSuchField,
                                ident,
                                format!(
                                    "struct `{}` has no field named `{}`",
                                    struct_.ident(),
                                    ident
                                ),
                                "no such field".into(),
                            )
                            .into());
                        };

                        let value = execute_expression(context, scope_path, &field.expr)?;
                        if value.type_() != field_definition.type_() {
                            return Err(Error::single(
                                ErrorId::TypeMismatch,
                                &field.expr,
                                format!(
                                    "type mismatch: expected {}, provided {}",
                                    field_definition.type_(),
                                    value.type_()
                                ),
                                "type mismatch".into(),
                            )
                            .into());
                        }
                        let old = values.insert(ident_str, value);
                        if old.is_some() {
                            return Err(Error::single(
                                ErrorId::DuplicateField,
                                ident,
                                format!("field `{}` specified more than once", ident,),
                                "used more than once".into(),
                            )
                            .into());
                        }
                    }
                    syn::Member::Unnamed(index) => {
                        return Err(Error::single(
                            ErrorId::FieldsKindMismatch,
                            index,
                            format!(
                                "expected named fields for struct `{}`, provided number `{}`",
                                struct_.ident(),
                                index.index
                            ),
                            "unexpected number field".into(),
                        )
                        .into());
                    }
                }
            }

            if values.len() != field_definitions.len() {
                let missing = field_definitions
                    .keys()
                    .filter(|key| !values.contains_key(key))
                    .collect_vec();
                return Err(Error::single(
                    ErrorId::MissingField,
                    &expr.path,
                    format!(
                        "missing {} in initializer of `{}`",
                        missing_fields_error_text(&missing),
                        struct_.ident(),
                    ),
                    "missing fields".into(),
                )
                .into());
            }

            FieldsValueKind::Named(values)
        }
        FieldsDefinitionKind::Unnamed(field_definitions) => {
            // Use `BTreeMap` for ordering by index.
            let mut values = BTreeMap::new();
            for field in &expr.fields {
                match &field.member {
                    syn::Member::Named(ident) => {
                        return Err(Error::single(
                            ErrorId::FieldsKindMismatch,
                            ident,
                            format!(
                                "expected unnamed fields for struct `{}`, provided `{}`",
                                struct_.ident(),
                                ident
                            ),
                            "unexpected named field".into(),
                        )
                        .into());
                    }
                    syn::Member::Unnamed(index) => {
                        let index_value = index.index.cinto_type::<usize>()?;
                        let Some(field_definition) = field_definitions.get(index_value) else {
                            return Err(Error::single(
                                ErrorId::NoSuchField,
                                index,
                                format!(
                                    "struct `{}` has no field `{}`",
                                    struct_.ident(),
                                    index.index
                                ),
                                "no such field".into(),
                            )
                            .into());
                        };

                        let value = execute_expression(context, scope_path, &field.expr)?;
                        if value.type_() != field_definition.type_() {
                            return Err(Error::single(
                                ErrorId::TypeMismatch,
                                &field.expr,
                                format!(
                                    "type mismatch: expected {}, provided {}",
                                    field_definition.type_(),
                                    value.type_()
                                ),
                                "type mismatch".into(),
                            )
                            .into());
                        }
                        let old = values.insert(index_value, value);
                        if old.is_some() {
                            return Err(Error::single(
                                ErrorId::DuplicateField,
                                index,
                                format!("field `{}` specified more than once", index.index),
                                "used more than once".into(),
                            )
                            .into());
                        }
                    }
                }
            }

            if values.len() != field_definitions.len() {
                let missing = (0..field_definitions.len())
                    .filter(|key| !values.contains_key(key))
                    .collect_vec();
                return Err(Error::single(
                    ErrorId::MissingField,
                    &expr.path,
                    format!(
                        "missing {} in initializer of `{}`",
                        missing_fields_error_text(&missing),
                        struct_.ident(),
                    ),
                    "missing fields".into(),
                )
                .into());
            }

            FieldsValueKind::Unnamed(values.into_values().collect())
        }
        FieldsDefinitionKind::Unit => {
            if let Some(field) = expr.fields.first() {
                return Err(Error::single(
                    ErrorId::FieldsKindMismatch,
                    &field.member,
                    format!(
                        "expected no fields for struct `{}`, provided `{}`",
                        struct_.ident(),
                        match &field.member {
                            syn::Member::Named(ident) => ident.to_string(),
                            syn::Member::Unnamed(index) => index.index.to_string(),
                        }
                    ),
                    "unexpected field".into(),
                )
                .into());
            }
            FieldsValueKind::Unit
        }
    };

    let value = StructValue::new_validated(struct_, fields);
    Ok(ValueBox::new(value))
}

fn execute_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &Expr,
) -> anyhow::Result<ValueBox> {
    match expr {
        Expr::Array(expr_array) => Err(unsupported(expr_array, "array expression").into()),
        Expr::Assign(expr_assign) => execute_assign_expression(context, scope_path, expr_assign),
        Expr::Async(expr_async) => Err(unsupported(expr_async, "async block").into()),
        Expr::Await(expr_await) => Err(unsupported(expr_await, "await expression").into()),
        Expr::Binary(expr_binary) => execute_binary_expression(context, scope_path, expr_binary),
        Expr::Unary(expr_unary) => execute_unary_expression(context, scope_path, expr_unary),
        Expr::Block(expr_block) => execute_block_expression(context, scope_path, expr_block),
        Expr::Break(expr_break) => Err(unsupported(expr_break, "break expression").into()),
        Expr::MethodCall(expr_call) => execute_method_call(context, scope_path, expr_call),
        Expr::Call(expr_call) => execute_function_call(context, scope_path, expr_call),
        Expr::Cast(expr_cast) => Err(unsupported(expr_cast, "cast expression").into()),
        Expr::Closure(expr_closure) => Err(unsupported(expr_closure, "closure expression").into()),
        Expr::Const(expr_const) => Err(unsupported(expr_const, "const block").into()),
        Expr::Continue(expr_continue) => {
            Err(unsupported(expr_continue, "continue expression").into())
        }
        Expr::Field(expr_field) => Err(unsupported(expr_field, "field access").into()),
        Expr::ForLoop(expr_for_loop) => Err(unsupported(expr_for_loop, "for loop").into()),
        Expr::Group(expr_group) => Err(unsupported(expr_group, "group expression").into()),
        Expr::If(expr_if) => execute_if_expression(context, scope_path, expr_if),
        Expr::Index(expr_index) => Err(unsupported(expr_index, "index expression").into()),
        Expr::Infer(expr_infer) => Err(unsupported(expr_infer, "`_` placeholder").into()),
        Expr::Let(expr_let) => Err(unsupported(expr_let, "`let` expression").into()),
        Expr::Lit(expr_lit) => handle_literal_expression(expr_lit),
        Expr::Loop(expr_loop) => Err(unsupported(expr_loop, "loop expression").into()),
        Expr::Macro(expr_macro) => execute_macro(context, scope_path, &expr_macro.mac),
        Expr::Match(expr_match) => execute_match_expression(context, scope_path, expr_match),
        Expr::Paren(expr_paren) => {
            if !expr_paren.attrs.is_empty() {
                return Err(
                    unsupported(expr_paren, "attributes on parenthesized expression").into(),
                );
            }
            execute_expression(context, scope_path, &expr_paren.expr)
        }
        Expr::Path(expr_path) => execute_path_expression(context, scope_path, expr_path),
        Expr::Range(expr_range) => Err(unsupported(expr_range, "range expression").into()),
        Expr::RawAddr(expr_raw_addr) => Err(unsupported(expr_raw_addr, "raw address-of").into()),
        Expr::Reference(expr_reference) => {
            execute_reference_expression(context, scope_path, expr_reference)
        }
        Expr::Repeat(expr_repeat) => Err(unsupported(expr_repeat, "repeat expression").into()),
        Expr::Return(expr_return) => Err(unsupported(expr_return, "return expression").into()),
        Expr::Struct(expr_struct) => execute_struct_expression(context, scope_path, expr_struct),
        Expr::Try(expr_try) => Err(unsupported(expr_try, "try `?` expression").into()),
        Expr::TryBlock(expr_try_block) => Err(unsupported(expr_try_block, "try block").into()),
        Expr::Tuple(expr_tuple) => Err(unsupported(expr_tuple, "tuple expression").into()),
        Expr::Unsafe(expr_unsafe) => Err(unsupported(expr_unsafe, "unsafe block").into()),
        Expr::Verbatim(token_stream) => {
            Err(unsupported(token_stream, "verbatim expression").into())
        }
        Expr::While(expr_while) => Err(unsupported(expr_while, "while loop").into()),
        Expr::Yield(expr_yield) => Err(unsupported(expr_yield, "yield expression").into()),
        other => Err(unsupported(other, "unknown expression kind").into()),
    }
}

pub fn syn_type_to_type(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    type_: &syn::Type,
) -> anyhow::Result<Type> {
    match type_ {
        syn::Type::Path(path) => {
            if let Some(qself) = &path.qself {
                return Err(unsupported(qself, "qualified type path").into());
            }
            let resolved_path = resolve_path(context, scope_path, &path.path)?;
            match resolved_path {
                ResolvedPath::Scope(scope_path) => {
                    Err(Error::single(
                        ErrorId::ExpectedType,
                        path,
                        // TODO: pretty print
                        format!("expected type, provided {:?}", scope_path),
                        "not a type".into(),
                    )
                    .into())
                }
                ResolvedPath::Type { type_, .. } => Ok(type_.clone()),
                ResolvedPath::Trait(trait_definition) => Err(Error::single(
                    ErrorId::ExpectedType,
                    path,
                    format!(
                        "expected type, provided trait `{}`",
                        trait_definition.syn_item.ident
                    ),
                    "not a type".into(),
                )
                .into()),
                ResolvedPath::EnumVariant { type_, variant, .. } => Err(Error::single(
                    ErrorId::ExpectedType,
                    path,
                    format!(
                        "expected type, provided enum value `{}::{}`",
                        type_.ident, variant
                    ),
                    "not a type".into(),
                )
                .into()),
                ResolvedPath::Function { definition } => Err(Error::single(
                    ErrorId::ExpectedType,
                    path,
                    format!("expected type, provided function `{}`", definition.ident()),
                    "not a type".into(),
                )
                .into()),
            }
        }
        syn::Type::Tuple(tuple) if tuple.elems.is_empty() => Ok(Type::Unit),
        _ => Err(unsupported(type_, "type").into()),
    }
}

fn syn_return_type_to_type(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    output: &syn::ReturnType,
) -> anyhow::Result<Type> {
    match output {
        syn::ReturnType::Default => Ok(Type::Unit),
        syn::ReturnType::Type(_, ty) => syn_type_to_type(context, scope_path, ty),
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
                            return Err(unsupported(v, "enum variants with fields").into());
                        }
                        Ok(v.ident.to_string())
                    })
                    .collect::<anyhow::Result<Vec<_>>>()?;
                context.scopes.get_mut(scope_path)?.type_namespace.add(
                    &item_enum.ident,
                    EnumDefinition {
                        ident: (&item_enum.ident).into(),
                        span: item_enum.span().into(),
                        variants,
                    },
                )?;
            }
            syn::Item::Struct(item_struct) => {
                let struct_ = StructDefinition::parse(context, scope_path, item_struct)?;
                context
                    .scopes
                    .get_mut(scope_path)?
                    .type_namespace
                    .add(&item_struct.ident, struct_)?;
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
                    ScopePathComponent::Module((&item_mod.ident).into()),
                    &item_mod.ident,
                )?;

                if let Some((_brace, content)) = &item_mod.content {
                    execute_module(context, &new_scope_path, content)?;
                } else {
                    return Err(unsupported(&item_mod, "external module file").into());
                }
            }
            syn::Item::Trait(item_trait) => {
                context.scopes.get_mut(scope_path)?.type_namespace.add(
                    &item_trait.ident,
                    TraitDefinition {
                        parent_scope_path: scope_path.clone(),
                        syn_item: Rc::new(item_trait.clone()),
                    },
                )?;
                context.scopes.add(
                    scope_path,
                    ScopePathComponent::Trait((&item_trait.ident).into()),
                    &item_trait.ident,
                )?;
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
                    return Err(unsupported(&item_impl.generics, "generics").into());
                }
                let self_type = syn_type_to_type(context, scope_path, &item_impl.self_ty)?;

                let mut trait_impl = None;
                if let Some((negative, trait_path, _for)) = &item_impl.trait_ {
                    if negative.is_some() {
                        return Err(unsupported(negative, "negative trait impl").into());
                    }
                    let resolved_trait_path = resolve_path(context, scope_path, trait_path)?;
                    let ResolvedPath::Trait(resolved_trait) = resolved_trait_path else {
                        return Err(Error::single(
                            ErrorId::ExpectedTrait,
                            trait_path,
                            format!("expected trait, found {:?}", resolved_trait_path),
                            "not a trait".into(),
                        )
                        .into());
                    };
                    trait_impl = Some(TraitImpl {
                        type_: self_type.clone(),
                        trait_: resolved_trait,
                        methods: Vec::new(),
                    });
                }
                for impl_item in &item_impl.items {
                    let syn::ImplItem::Fn(impl_item_fn) = impl_item else {
                        return Err(unsupported(impl_item, "non-fn impl item").into());
                    };
                    let first_arg = impl_item_fn.sig.inputs.first();
                    let Some(syn::FnArg::Receiver(receiver)) = first_arg else {
                        return Err(unsupported(impl_item_fn, "method without receiver").into());
                    };
                    if receiver.reference.is_some() || receiver.colon_token.is_some() {
                        return Err(unsupported(
                            receiver,
                            "only bare `self` receiver is supported",
                        )
                        .into());
                    }
                    let item_fn = syn::ItemFn {
                        attrs: impl_item_fn.attrs.clone(),
                        vis: impl_item_fn.vis.clone(),
                        sig: impl_item_fn.sig.clone(),
                        block: Box::new(impl_item_fn.block.clone()),
                    };
                    let arguments_with_receiver = impl_item_fn
                        .sig
                        .inputs
                        .iter()
                        .map(|arg| match arg {
                            // TODO: replace with actual receiver type
                            syn::FnArg::Receiver(_) => Ok(self_type.clone()),
                            syn::FnArg::Typed(pt) => syn_type_to_type(context, scope_path, &pt.ty),
                        })
                        .collect::<anyhow::Result<Vec<_>>>()?;
                    let return_type =
                        syn_return_type_to_type(context, scope_path, &impl_item_fn.sig.output)?;
                    let method = Method {
                        self_type: self_type.clone(),
                        trait_: None,
                        has_receiver_argument: true,
                        name: impl_item_fn.sig.ident.clone(),
                        arguments: arguments_with_receiver,
                        return_type,
                        kind: MethodKind::Normal(Rc::new(item_fn)),
                    };

                    if let Some(trait_impl) = &mut trait_impl {
                        trait_impl.methods.push(method);
                    } else {
                        let package = context
                            .packages
                            .get_mut(scope_path.package_id())
                            .with_context(|| {
                                format!("unknown package {:?}", scope_path.package_id())
                            })?;
                        package.methods.insert(
                            (self_type.clone(), impl_item_fn.sig.ident.to_string()),
                            method,
                        );
                    }
                }
                if let Some(trait_impl) = trait_impl {
                    // TODO: check conformance to trait
                    let package = context
                        .packages
                        .get_mut(scope_path.package_id())
                        .with_context(|| {
                            format!("unknown package {:?}", scope_path.package_id())
                        })?;
                    package
                        .trait_impls
                        .entry(trait_impl.type_.clone())
                        .or_default()
                        .push(trait_impl);
                }
            }
            syn::Item::Fn(item_fn) => {
                let arguments = item_fn
                    .sig
                    .inputs
                    .iter()
                    .filter_map(|arg| match arg {
                        syn::FnArg::Typed(pt) => {
                            Some(syn_type_to_type(context, scope_path, &pt.ty))
                        }
                        _ => None,
                    })
                    .collect::<anyhow::Result<Vec<_>>>()?;
                let return_type =
                    syn_return_type_to_type(context, scope_path, &item_fn.sig.output)?;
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
