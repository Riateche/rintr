#![allow(clippy::single_match)]

mod assign;
mod binary;
mod block;
pub mod function;
mod function_call;
mod if_;
mod literal;
mod macro_;
mod match_;
mod method_call;
mod path;
mod reference;
mod struct_;
mod unary;

use {
    crate::{
        binding::{Binding, BindingFrameKind},
        context::InterpreterContext,
        definitions::{EnumDefinition, FunctionDefinition, ModuleDefinition},
        error::{Error, ErrorId, unsupported},
        executor::{
            assign::execute_assign_expression,
            binary::execute_binary_expression,
            block::{execute_block_expression, execute_block_inner},
            function_call::execute_function_call,
            if_::execute_if_expression,
            macro_::execute_macro,
            match_::execute_match_expression,
            method_call::execute_method_call,
            path::execute_path_expression,
            reference::execute_reference_expression,
            struct_::execute_struct_expression,
            unary::execute_unary_expression,
        },
        method::{Method, MethodKind},
        name_resolver::{ResolvedPath, resolve_path},
        scope::{ScopePath, ScopePathComponent},
        struct_::StructDefinition,
        trait_::{TraitDefinition, TraitImpl},
        type_::{FnType, Type},
        value::ValueBox,
    },
    anyhow::Context,
    proc_macro2::Span,
    std::rc::Rc,
    syn::{Expr, Ident, spanned::Spanned},
    tracing::warn,
};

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
        Expr::Lit(expr_lit) => literal::handle_literal_expression(expr_lit),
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
        crate::{
            Interpreter, executor::block::execute_block, source::SourceKind, span::parse_tokens,
        },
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
