//! Executing Rust code.
//!
//! Main stages of loading and preprocessing the code:
//!
//! 1. **Tokenization**: using `proc-macro2-send`.
//! 2. **Syntax tree parsing**: using `syn-send`.
//! 3. **Scope initialization**: we determine `ScopePath` and create a `Scope` for every
//!    syntactic structure that has significance in name resolution: module, type, trait,
//!    impl block, function, closure, block, etc. During that phase, we also
//!    create namespace items for all encountered declarations (except imports).
//! 4. **Import resolution**: we process `use` statements and insert new namespace items
//!    created by them. (Note: for glob imports, we only resolve the base path, but we don't insert
//!    namespace items.)
//! 5. **Impl registration**: now that we can parse type and trait references in the code,
//!    we enumerate items in `impl` blocks and place them in namespaces
//!    or in the method registry or trait impl registry, depending on the item types.
//! 6. **Execution**: with namespaces and method/impl registries fully initialized, we're
//!    prepared to execute any function. Full item definitions will be lazily initialized when
//!    encountered.

mod assign;
mod binary;
mod block;
mod break_;
mod continue_;
mod function_call;
mod if_;
mod init_scopes;
mod literal;
mod macro_;
mod match_;
mod method_call;
mod path;
mod reference;
mod return_;
mod struct_;
mod unary;
mod while_;

pub use {function_call::call_function, init_scopes::init_scopes_for_items};

use {
    crate::{
        CORE_PACKAGE_ID,
        binding::{Binding, BindingFrameKind},
        context::InterpreterContext,
        definitions::{
            ConstItem, FunctionDefinition, FunctionItem, GenericTypeParameter, MethodDefinition,
            MethodItem, TraitImpl,
        },
        error::{Error, ErrorId, unsupported},
        executor::{
            assign::execute_assign_expression,
            binary::execute_binary_expression,
            block::{execute_block_expression, execute_block_inner},
            break_::execute_break_expression,
            continue_::execute_continue_expression,
            function_call::execute_function_call,
            if_::execute_if_expression,
            init_scopes::parse_visibility,
            macro_::execute_macro,
            match_::execute_match_expression,
            method_call::execute_method_call,
            path::execute_path_expression,
            reference::execute_reference_expression,
            return_::execute_return_expression,
            struct_::execute_struct_expression,
            unary::execute_unary_expression,
            while_::execute_while_expression,
        },
        name_resolver::resolve_path_as_type,
        namespace::{ValueNamespaceItem, ValueNamespaceItemKind},
        package_id::LANGUAGE_PRELUDE_PACKAGE_ID,
        scope_path::{ScopePath, ScopePathComponent},
        type_::{Type, TypeHint},
        value::ValueBox,
    },
    anyhow::{Context, bail, ensure},
    indexmap::IndexMap,
    proc_macro2::Span,
    quote::ToTokens,
    std::borrow::Cow,
    syn::{Expr, Ident, spanned::Spanned},
};

fn bool_value(value: &ValueBox, span: &impl Spanned) -> anyhow::Result<bool> {
    value
        .with(span, |value| value.downcast_ref::<bool>().copied())?
        .ok_or_else(|| {
            Error::single(
                ErrorId::TypeMismatch,
                span,
                format!(
                    "type mismatch: expected {}, provided {}",
                    Type::Bool,
                    value.type_()
                ),
                "type mismatch".into(),
            )
            .into()
        })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Label(Ident);

impl From<syn::Label> for Label {
    fn from(value: syn::Label) -> Self {
        Self(value.name.ident.clone())
    }
}

impl From<syn::Lifetime> for Label {
    fn from(value: syn::Lifetime) -> Self {
        Self(value.ident.clone())
    }
}

pub struct BreakRequest {
    pub span: Span,
    pub label: Option<Label>,
    pub value: Option<ValueBox>,
}

impl BreakRequest {
    pub fn break_outside_loop_error(&self) -> Error {
        Error::single(
            ErrorId::BreakOutsideLoop,
            &self.span,
            "`break` outside of a loop or labeled block".into(),
            "cannot `break` outside of a loop or labeled block".into(),
        )
    }
}

pub struct ContinueRequest {
    pub span: Span,
    pub label: Option<Label>,
}

impl ContinueRequest {
    pub fn continue_outside_loop_error(&self) -> Error {
        Error::single(
            ErrorId::ContinueOutsideLoop,
            &self.span,
            "`continue` outside of a loop or labeled block".into(),
            "cannot `continue` outside of a loop or labeled block".into(),
        )
    }
}

pub struct ReturnRequest {
    pub span: Span,
    pub value: Option<ValueBox>,
}

impl ReturnRequest {
    pub fn return_outside_fn_error(&self) -> Error {
        Error::single(
            ErrorId::ReturnOutsideFn,
            &self.span,
            "`return` statement outside of function body".into(),
            "cannot `return` outside of a function".into(),
        )
    }
}

pub enum ExpressionOutput {
    Value(ValueBox),
    Break(BreakRequest),
    Continue(ContinueRequest),
    Return(ReturnRequest),
}

#[macro_export]
macro_rules! pass_control_flow {
    ($value:expr) => {
        match $value {
            $crate::executor::ExpressionOutput::Value(value) => value,
            other => return Ok(other),
        }
    };
}

impl ExpressionOutput {
    fn check_type(self, type_hint: &TypeHint, expr: &impl Spanned) -> anyhow::Result<Self> {
        match self {
            ExpressionOutput::Value(value) => {
                Ok(ExpressionOutput::Value(check_type(value, type_hint, expr)?))
            }
            _ => Ok(self),
        }
    }
}

fn check_type(
    value: ValueBox,
    type_hint: &TypeHint,
    expr: &impl Spanned,
) -> anyhow::Result<ValueBox> {
    if let TypeHint::Exact(expected_type) = type_hint {
        let value_type = value.type_();
        if value_type != expected_type {
            return Err(Error::single(
                ErrorId::TypeMismatch,
                expr,
                format!(
                    "type mismatch: expected {}, provided {}",
                    expected_type.clone(),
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
    _scope_path: &ScopePath,
    receiver_type: Type,
    method_name: &Ident,
    mut diagnostics_methods: Option<&mut Vec<(MethodDefinition, String)>>,
) -> anyhow::Result<Option<MethodDefinition>> {
    let receiver_owner_package = receiver_type.owner_package();
    let mut possible_packages = vec![receiver_owner_package];
    if receiver_owner_package == &*LANGUAGE_PRELUDE_PACKAGE_ID {
        possible_packages.push(&*CORE_PACKAGE_ID);
    }
    for package in possible_packages {
        if let Some(method) = context
            .scopes
            .method(package, &receiver_type, method_name)?
        {
            let method = method.resolved(context)?;
            if !method.has_receiver_argument() {
                if let Some(diagnostics_methods) = &mut diagnostics_methods {
                    diagnostics_methods.push((
                        method.clone(),
                        "this is an associated function, not a method".into(),
                    ));
                }
            } else {
                // TODO: verify receiver type.
                return Ok(Some(method));
            }
        }
    }

    // TODO: check trait impls in packages that own all traits that are currently in scope.
    for trait_impl in context.scopes.all_trait_impls(&receiver_type) {
        // TODO: check that trait impl bounds are satisfied and trait is in scope.
        if trait_impl.has_method(&method_name.to_string()) {
            let resolved = trait_impl.resolved(context)?;
            let method = resolved
                .methods()
                .iter()
                .find(|m| m.name() == method_name)
                .context("missing method after filtering by name")?;
            if !method.has_receiver_argument() {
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
    Ok(None)
}

fn call_method(
    context: &mut InterpreterContext,
    span: &impl Spanned,
    method: &MethodDefinition,
    mut args: Vec<(Cow<'_, Span>, ValueBox)>,
) -> anyhow::Result<ValueBox> {
    if !method.generics().is_empty() {
        bail!("attempted to call generic method without instantiating");
    }
    if method.arguments().len() != args.len() {
        return Err(Error::single(
            ErrorId::InvalidNumberOfArguments,
            span,
            format!(
                "invalid number of arguments: expected {}, provided {}",
                method.arguments().len(),
                args.len(),
            ),
            "invalid number of arguments".into(),
        )
        .into());
    }
    for (((provided_arg_span, provided_arg), expected_arg_type), item_arg) in args
        .iter()
        .zip(method.arguments())
        .zip(&method.item().sig.inputs)
    {
        if provided_arg.type_() != expected_arg_type {
            return Err(Error::single(
                ErrorId::TypeMismatch,
                &**provided_arg_span,
                format!(
                    "type mismatch: expected {}, provided {}",
                    expected_arg_type,
                    provided_arg.type_()
                ),
                "type mismatch".into(),
            )
            .with_detail(item_arg, "function argument declared here".into())
            .into());
        }
    }
    if let Some(builtin) = method.builtin() {
        builtin(&args)
    } else {
        let bindings = context.binding_frames.push_frame(
            BindingFrameKind::Function,
            method.method_scope_path().clone(),
        );

        if let Some(syn::FnArg::Receiver(receiver)) = method.item().sig.inputs.first() {
            let self_ident = proc_macro2::Ident::new("self", receiver.self_token.span.clone());
            bindings.add_binding(Binding::new(self_ident, args.remove(0).1));
        }

        for (fn_arg, value) in method
            .item()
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
            method.method_scope_path(),
            &method.item().block,
            &TypeHint::Exact(method.return_type().clone()),
        );
        context.binding_frames.pop_frame()?;
        match result? {
            ExpressionOutput::Value(value) => Ok(value),
            ExpressionOutput::Break(request) => Err(request.break_outside_loop_error().into()),
            ExpressionOutput::Continue(request) => {
                Err(request.continue_outside_loop_error().into())
            }
            ExpressionOutput::Return(request) => check_type(
                request.value.unwrap_or_else(|| ValueBox::new(())),
                &TypeHint::Exact(method.return_type().clone()),
                &request.span,
            ),
        }
    }
}

pub fn execute_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &Expr,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let result = match expr {
        Expr::Array(expr_array) => Err(unsupported(expr_array, "array expression").into()),
        Expr::Assign(expr_assign) => execute_assign_expression(context, scope_path, expr_assign),
        Expr::Async(expr_async) => Err(unsupported(expr_async, "async block").into()),
        Expr::Await(expr_await) => Err(unsupported(expr_await, "await expression").into()),
        Expr::Binary(expr_binary) => execute_binary_expression(context, scope_path, expr_binary),
        Expr::Unary(expr_unary) => execute_unary_expression(context, scope_path, expr_unary),
        Expr::Block(expr_block) => {
            execute_block_expression(context, scope_path, expr_block, type_hint)
        }
        Expr::Break(expr_break) => execute_break_expression(context, scope_path, expr_break),
        Expr::MethodCall(expr_call) => {
            execute_method_call(context, scope_path, expr_call, type_hint)
        }
        Expr::Call(expr_call) => execute_function_call(context, scope_path, expr_call, type_hint),
        Expr::Cast(expr_cast) => Err(unsupported(expr_cast, "cast expression").into()),
        Expr::Closure(expr_closure) => Err(unsupported(expr_closure, "closure expression").into()),
        Expr::Const(expr_const) => Err(unsupported(expr_const, "const block").into()),
        Expr::Continue(expr_continue) => execute_continue_expression(expr_continue),
        Expr::Field(expr_field) => Err(unsupported(expr_field, "field access").into()),
        Expr::ForLoop(expr_for_loop) => Err(unsupported(expr_for_loop, "for loop").into()),
        Expr::Group(expr_group) => Err(unsupported(expr_group, "group expression").into()),
        Expr::If(expr_if) => execute_if_expression(context, scope_path, expr_if, type_hint),
        Expr::Index(expr_index) => Err(unsupported(expr_index, "index expression").into()),
        Expr::Infer(expr_infer) => Err(unsupported(expr_infer, "`_` placeholder").into()),
        Expr::Let(expr_let) => Err(unsupported(expr_let, "`let` expression").into()),
        Expr::Lit(expr_lit) => {
            let value = literal::handle_literal_expression(expr_lit, type_hint)?;
            check_type(value, type_hint, expr_lit).map(ExpressionOutput::Value)
        }
        Expr::Loop(expr_loop) => Err(unsupported(expr_loop, "loop expression").into()),
        Expr::Macro(expr_macro) => execute_macro(context, scope_path, &expr_macro.mac, type_hint),
        Expr::Match(expr_match) => {
            execute_match_expression(context, scope_path, expr_match, type_hint)
        }
        Expr::Paren(expr_paren) => {
            execute_expression(context, scope_path, &expr_paren.expr, type_hint)
        }
        Expr::Path(expr_path) => execute_path_expression(context, scope_path, expr_path, type_hint)
            .map(ExpressionOutput::Value),
        Expr::Range(expr_range) => Err(unsupported(expr_range, "range expression").into()),
        Expr::RawAddr(expr_raw_addr) => Err(unsupported(expr_raw_addr, "raw address-of").into()),
        Expr::Reference(expr_reference) => {
            execute_reference_expression(context, scope_path, expr_reference, type_hint)
        }
        Expr::Repeat(expr_repeat) => Err(unsupported(expr_repeat, "repeat expression").into()),
        Expr::Return(expr_return) => execute_return_expression(context, scope_path, expr_return),
        Expr::Struct(expr_struct) => execute_struct_expression(context, scope_path, expr_struct),
        Expr::Try(expr_try) => Err(unsupported(expr_try, "try `?` expression").into()),
        Expr::TryBlock(expr_try_block) => Err(unsupported(expr_try_block, "try block").into()),
        Expr::Tuple(expr_tuple) => {
            if expr_tuple.elems.is_empty() {
                Ok(ExpressionOutput::Value(ValueBox::new(())))
            } else {
                Err(unsupported(expr_tuple, "tuple expression").into())
            }
        }
        Expr::Unsafe(expr_unsafe) => Err(unsupported(expr_unsafe, "unsafe block").into()),
        Expr::Verbatim(token_stream) => {
            Err(unsupported(token_stream, "verbatim expression").into())
        }
        Expr::While(expr_while) => {
            execute_while_expression(context, scope_path, expr_while, type_hint)
        }
        Expr::Yield(expr_yield) => Err(unsupported(expr_yield, "yield expression").into()),
        other => Err(unsupported(other, "unknown expression kind").into()),
    };
    result?.check_type(type_hint, expr)
}

pub fn syn_type_to_type(
    context: &InterpreterContext,
    scope_path: &ScopePath,
    type_: &syn::Type,
) -> anyhow::Result<Type> {
    match type_ {
        syn::Type::Path(path) => {
            if let Some(qself) = &path.qself {
                return Err(unsupported(qself, "qualified type path").into());
            }
            resolve_path_as_type(context, scope_path, &path.path)
        }
        syn::Type::Slice(slice) => {
            let item = syn_type_to_type(context, scope_path, &slice.elem)?;
            Ok(Type::Slice {
                item: Box::new(item),
            })
        }
        syn::Type::Tuple(tuple) if tuple.elems.is_empty() => Ok(Type::Unit),
        syn::Type::Reference(reference) => {
            let target = syn_type_to_type(context, scope_path, &reference.elem)?;
            if reference.mutability.is_some() {
                Ok(Type::RefMut {
                    target: Box::new(target),
                })
            } else {
                Ok(Type::Ref {
                    target: Box::new(target),
                })
            }
        }
        _ => Err(unsupported(type_, "type").into()),
    }
}

pub fn syn_return_type_to_type(
    context: &InterpreterContext,
    scope_path: &ScopePath,
    output: &syn::ReturnType,
) -> anyhow::Result<Type> {
    match output {
        syn::ReturnType::Default => Ok(Type::Unit),
        syn::ReturnType::Type(_, ty) => syn_type_to_type(context, scope_path, ty),
    }
}

#[allow(dead_code)]
fn type_has_generics(type_: &syn::Type) -> bool {
    match type_ {
        syn::Type::Array(t) => type_has_generics(&t.elem),
        syn::Type::BareFn(t) => t
            .inputs
            .iter()
            .map(|arg| &arg.ty)
            .chain(match &t.output {
                syn::ReturnType::Default => None,
                syn::ReturnType::Type(_, t) => Some(&**t),
            })
            .any(type_has_generics),
        syn::Type::Group(t) => type_has_generics(&t.elem),
        syn::Type::Paren(t) => type_has_generics(&t.elem),
        syn::Type::Path(t) => t.path.segments.iter().any(|s| !s.arguments.is_empty()),
        syn::Type::Ptr(t) => type_has_generics(&t.elem),
        syn::Type::Reference(t) => type_has_generics(&t.elem),
        syn::Type::Slice(t) => type_has_generics(&t.elem),
        syn::Type::Tuple(t) => t.elems.iter().any(type_has_generics),
        syn::Type::ImplTrait(_)
        | syn::Type::Infer(_)
        | syn::Type::Macro(_)
        | syn::Type::Never(_)
        | syn::Type::TraitObject(_)
        | syn::Type::Verbatim(_) => false,
        _ => false,
    }
}

pub fn register_impls<'a>(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    items: impl Iterator<Item = &'a syn::Item>,
) -> anyhow::Result<()> {
    for item in items {
        match item {
            syn::Item::Impl(item_impl) => {
                let impl_scope_path = scope_path.join(ScopePathComponent::impl_(item_impl));
                if !item_impl.generics.params.is_empty() {
                    continue; // unsupported for now
                }
                let self_type = match syn_type_to_type(context, scope_path, &item_impl.self_ty) {
                    Ok(t) => t,
                    Err(err) => {
                        tracing::trace!(
                            "skipping impl for unsupported type: {:?} (error: {})",
                            &item_impl.self_ty.to_token_stream(),
                            err
                        );
                        continue;
                    }
                };
                context.scopes.get_mut(&impl_scope_path)?.self_type = Some(self_type.clone());

                if let Some((negative, trait_path, _for)) = &item_impl.trait_ {
                    if negative.is_some()
                        || trait_path.segments.iter().any(|s| !s.arguments.is_empty())
                    {
                        continue; // unsupported for now
                    }

                    let trait_impl = TraitImpl::parse(context, scope_path, item_impl)?;
                    context
                        .scopes
                        .add_trait_impl(scope_path.package_id(), trait_impl)?;
                } else {
                    // Not trait impl, just regular impl.
                    for impl_item in &item_impl.items {
                        match impl_item {
                            syn::ImplItem::Fn(impl_item_fn) => {
                                let impl_fn_scope = impl_scope_path.join(
                                    ScopePathComponent::Function(impl_item_fn.sig.ident.clone()),
                                );
                                let generics = context.scopes.get(&impl_fn_scope)?.generics.clone();
                                if impl_item_fn
                                    .sig
                                    .inputs
                                    .iter()
                                    .any(|input| matches!(input, syn::FnArg::Receiver(_)))
                                {
                                    let method = MethodItem::new(
                                        impl_scope_path.clone(),
                                        self_type.clone(),
                                        impl_item_fn.clone(),
                                    );
                                    context.scopes.add_method(scope_path.package_id(), method)?;
                                } else {
                                    let Some(type_scope) = self_type.type_scope() else {
                                        return Err(unsupported(
                                            impl_item_fn,
                                            &format!("associated function for type {self_type}"),
                                        )
                                        .into());
                                    };
                                    let visibility =
                                        parse_visibility(context, scope_path, &impl_item_fn.vis)?;
                                    let scope = context.scopes.get_mut(&type_scope)?;
                                    scope.value_namespace.add(
                                        &impl_item_fn.sig.ident,
                                        ValueNamespaceItem {
                                            visibility,
                                            kind: ValueNamespaceItemKind::Function(
                                                FunctionItem::new(
                                                    impl_fn_scope,
                                                    generics,
                                                    impl_item_fn.clone(),
                                                ),
                                            ),
                                        },
                                    )?;
                                }
                            }
                            syn::ImplItem::Const(impl_item_const) => {
                                let Some(type_scope) = self_type.type_scope() else {
                                    return Err(unsupported(
                                        impl_item_const,
                                        &format!("associated const for type {self_type}"),
                                    )
                                    .into());
                                };

                                let visibility =
                                    parse_visibility(context, scope_path, &impl_item_const.vis)?;
                                let scope = context.scopes.get_mut(&type_scope)?;
                                scope.value_namespace.add(
                                    &impl_item_const.ident,
                                    ValueNamespaceItem {
                                        visibility,
                                        kind: ValueNamespaceItemKind::Const(ConstItem::new(
                                            type_scope,
                                            impl_item_const.clone(),
                                        )),
                                    },
                                )?;
                            }

                            _ => {
                                return Err(unsupported(impl_item, "non-fn impl item").into());
                            }
                        };
                    }
                }
            }
            syn::Item::Mod(item_mod) => {
                let new_scope_path =
                    scope_path.join(ScopePathComponent::Module(item_mod.ident.clone()));

                if let Some((_brace, content)) = &item_mod.content {
                    register_impls(context, &new_scope_path, content.iter())?;
                } else {
                    return Err(unsupported(&item_mod, "external module file").into());
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[derive(Debug)]
enum FunctionOrMethod<'a> {
    Function(&'a FunctionDefinition),
    Method(&'a MethodDefinition),
}

impl<'a> FunctionOrMethod<'a> {
    fn argument_types(&self) -> &[Type] {
        match self {
            FunctionOrMethod::Function(function) => function.fn_type().arguments(),
            FunctionOrMethod::Method(method) => method.arguments(),
        }
    }

    fn return_type(&self) -> &Type {
        match self {
            FunctionOrMethod::Function(function) => function.fn_type().return_type(),
            FunctionOrMethod::Method(method) => method.return_type(),
        }
    }

    fn generics(&self) -> &[GenericTypeParameter] {
        match self {
            FunctionOrMethod::Function(function) => function.generics(),
            FunctionOrMethod::Method(method) => method.generics(),
        }
    }

    fn description_for_error(&self) -> String {
        match self {
            FunctionOrMethod::Function(function) => format!("function `{}`", function.ident()),
            FunctionOrMethod::Method(method) => format!("method `{}`", method.name()),
        }
    }
}

fn infer_generic_params(
    item: FunctionOrMethod<'_>,
    arguments: &[(Cow<'_, Span>, ValueBox)],
    call_span: &Span,
    call_func_span: &Span,
    type_hint: &TypeHint,
) -> anyhow::Result<Vec<Type>> {
    let mut inferred = IndexMap::<GenericTypeParameter, Type>::new();
    for ((provided_span, provided), expected) in arguments.iter().zip(item.argument_types()) {
        infer_generic_params_from_item(expected, provided_span, provided.type_(), &mut inferred)?;
    }
    match type_hint {
        TypeHint::Exact(type_) | TypeHint::Likely(type_) => {
            infer_generic_params_from_item(type_, call_span, item.return_type(), &mut inferred)?;
        }
        TypeHint::Infer => {}
    }
    let mut output = Vec::new();
    for param in item.generics() {
        let Some(type_) = inferred.swap_remove(param) else {
            dbg!(&item);
            dbg!(&arguments);
            dbg!(&call_span);
            dbg!(&call_func_span);
            dbg!(&type_hint);

            return Err(Error::single(
                ErrorId::CannotInferType,
                call_func_span,
                "type annotation needed".into(),
                format!(
                    "cannot infer type of the type parameter `{}` declared on the {}",
                    param.ident(),
                    item.description_for_error(),
                ),
            )
            .into());
        };
        output.push(type_);
    }
    ensure!(inferred.is_empty(), "leftover generics: {inferred:?}");

    Ok(output)
}

fn infer_generic_params_from_item(
    expected: &Type,
    provided_span: &Span,
    provided: &Type,
    out: &mut IndexMap<GenericTypeParameter, Type>,
) -> anyhow::Result<()> {
    if expected == provided {
        return Ok(());
    }

    match (expected, provided) {
        (Type::GenericParameter(expected_param), provided) => {
            infer_generic_params_from_param_and_other(
                provided_span,
                expected_param,
                provided,
                out,
            )?;
        }
        (expected, Type::GenericParameter(provided_param)) => {
            infer_generic_params_from_param_and_other(
                provided_span,
                provided_param,
                expected,
                out,
            )?;
        }
        (Type::Enum(expected), Type::Enum(provided)) => {
            if expected.scope_path() == provided.scope_path()
                && expected.generics().len() == provided.generics().len()
            {
                for (expected, provided) in expected.generics().iter().zip(provided.generics()) {
                    infer_generic_params_from_item(expected, provided_span, provided, out)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn infer_generic_params_from_param_and_other(
    provided_span: &Span,
    param: &GenericTypeParameter,
    other: &Type,
    out: &mut IndexMap<GenericTypeParameter, Type>,
) -> anyhow::Result<()> {
    match out.entry(param.clone()) {
        indexmap::map::Entry::Vacant(entry) => {
            entry.insert(other.clone());
        }
        indexmap::map::Entry::Occupied(entry) => {
            if entry.get() != other {
                return Err(Error::single(
                    ErrorId::TypeMismatch,
                    provided_span,
                    format!(
                        "type mismatch: expected {}, provided {}",
                        entry.get(),
                        other
                    ),
                    "type mismatch".into(),
                )
                .into());
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use {
        crate::{
            DEFAULT_PACKAGE_ID, Interpreter,
            executor::block::execute_block,
            parser::parse_tokens,
            type_::{Type, TypeHint},
        },
        anyhow::Context,
    };

    #[test]
    fn check_scope_balance() -> anyhow::Result<()> {
        crate::tracing::init_for_test();
        let mut interpreter = Interpreter::builder()
            .set_cache_enabled(false)
            .capture_stdout(true)
            .build();

        let source_code = r#"
fn main() {
    let a = 1_u32;
    let b = 2_u32;
    println!("{}", a + b);
}"#;

        let tokens = parse_tokens("<unnamed>", source_code)?;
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

        let path = DEFAULT_PACKAGE_ID.root_scope_path();
        execute_block(
            &mut interpreter.context,
            &path,
            &main_fn.block,
            &TypeHint::Exact(Type::Unit),
        )?;
        Ok(())
    }
}
