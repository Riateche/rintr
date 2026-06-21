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
        binding::{Binding, BindingFrameKind},
        context::InterpreterContext,
        definitions::{
            ConstDefinition, EnumDefinition, EnumVariantDefinition, FunctionDefinition,
            FunctionImplementation, ModuleDefinition, StructDefinition,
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
        import::{Import, ImportTargetPath, ResolveState},
        method::{Method, MethodKind},
        name_resolver::{resolve_path_as_trait, resolve_path_as_type},
        namespace::{
            NamespaceKind, ValueNamespaceStage1Item, ValueNamespaceStage1ItemKind, Visibility,
        },
        scope_path::{ScopePath, ScopePathComponent},
        trait_::{TraitDefinition, TraitImpl},
        type_::{FnType, Type},
        value::ValueBox,
    },
    anyhow::{Context, bail},
    proc_macro2::Span,
    std::{collections::BTreeMap, sync::Arc},
    strum::IntoEnumIterator,
    syn::{Expr, Ident, UseTree, spanned::Spanned},
    tracing::debug,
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
    fn check_type(self, expected_type: Option<&Type>, expr: &impl Spanned) -> anyhow::Result<Self> {
        match self {
            ExpressionOutput::Value(value) => Ok(ExpressionOutput::Value(check_type(
                value,
                expected_type,
                expr,
            )?)),
            _ => Ok(self),
        }
    }
}

fn check_type(
    value: ValueBox,
    expected_type: Option<&Type>,
    expr: &impl Spanned,
) -> anyhow::Result<ValueBox> {
    if let Some(expected_return_type) = expected_type {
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
    // TODO: select package that own the receiver type instead.
    if let Some(method) =
        context
            .scopes
            .method(scope_path.package_id(), &receiver_type, method_name)?
    {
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
    for trait_impl in context
        .scopes
        .trait_impls(scope_path.package_id(), &receiver_type)?
    {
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
            match result? {
                ExpressionOutput::Value(value) => Ok(value),
                ExpressionOutput::Break(request) => Err(request.break_outside_loop_error().into()),
                ExpressionOutput::Continue(request) => {
                    Err(request.continue_outside_loop_error().into())
                }
                ExpressionOutput::Return(request) => check_type(
                    request.value.unwrap_or_else(|| ValueBox::new(())),
                    Some(&method.return_type),
                    &request.span,
                ),
            }
        }
        MethodKind::Builtin(f) => f(&args),
    }
}

pub fn execute_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &Expr,
    expected_type: Option<&Type>,
) -> anyhow::Result<ExpressionOutput> {
    let result = match expr {
        Expr::Array(expr_array) => Err(unsupported(expr_array, "array expression").into()),
        Expr::Assign(expr_assign) => execute_assign_expression(context, scope_path, expr_assign),
        Expr::Async(expr_async) => Err(unsupported(expr_async, "async block").into()),
        Expr::Await(expr_await) => Err(unsupported(expr_await, "await expression").into()),
        Expr::Binary(expr_binary) => execute_binary_expression(context, scope_path, expr_binary),
        Expr::Unary(expr_unary) => execute_unary_expression(context, scope_path, expr_unary),
        Expr::Block(expr_block) => {
            execute_block_expression(context, scope_path, expr_block, expected_type)
        }
        Expr::Break(expr_break) => execute_break_expression(context, scope_path, expr_break),
        Expr::MethodCall(expr_call) => execute_method_call(context, scope_path, expr_call),
        Expr::Call(expr_call) => execute_function_call(context, scope_path, expr_call),
        Expr::Cast(expr_cast) => Err(unsupported(expr_cast, "cast expression").into()),
        Expr::Closure(expr_closure) => Err(unsupported(expr_closure, "closure expression").into()),
        Expr::Const(expr_const) => Err(unsupported(expr_const, "const block").into()),
        Expr::Continue(expr_continue) => execute_continue_expression(expr_continue),
        Expr::Field(expr_field) => Err(unsupported(expr_field, "field access").into()),
        Expr::ForLoop(expr_for_loop) => Err(unsupported(expr_for_loop, "for loop").into()),
        Expr::Group(expr_group) => Err(unsupported(expr_group, "group expression").into()),
        Expr::If(expr_if) => execute_if_expression(context, scope_path, expr_if, expected_type),
        Expr::Index(expr_index) => Err(unsupported(expr_index, "index expression").into()),
        Expr::Infer(expr_infer) => Err(unsupported(expr_infer, "`_` placeholder").into()),
        Expr::Let(expr_let) => Err(unsupported(expr_let, "`let` expression").into()),
        Expr::Lit(expr_lit) => {
            let value = literal::handle_literal_expression(expr_lit, expected_type)?;
            check_type(value, expected_type, expr_lit).map(ExpressionOutput::Value)
        }
        Expr::Loop(expr_loop) => Err(unsupported(expr_loop, "loop expression").into()),
        Expr::Macro(expr_macro) => {
            execute_macro(context, scope_path, &expr_macro.mac, expected_type)
        }
        Expr::Match(expr_match) => {
            execute_match_expression(context, scope_path, expr_match, expected_type)
        }
        Expr::Paren(expr_paren) => {
            execute_expression(context, scope_path, &expr_paren.expr, expected_type)
        }
        Expr::Path(expr_path) => {
            execute_path_expression(context, scope_path, expr_path).map(ExpressionOutput::Value)
        }
        Expr::Range(expr_range) => Err(unsupported(expr_range, "range expression").into()),
        Expr::RawAddr(expr_raw_addr) => Err(unsupported(expr_raw_addr, "raw address-of").into()),
        Expr::Reference(expr_reference) => {
            execute_reference_expression(context, scope_path, expr_reference, expected_type)
        }
        Expr::Repeat(expr_repeat) => Err(unsupported(expr_repeat, "repeat expression").into()),
        Expr::Return(expr_return) => execute_return_expression(context, scope_path, expr_return),
        Expr::Struct(expr_struct) => execute_struct_expression(context, scope_path, expr_struct),
        Expr::Try(expr_try) => Err(unsupported(expr_try, "try `?` expression").into()),
        Expr::TryBlock(expr_try_block) => Err(unsupported(expr_try_block, "try block").into()),
        Expr::Tuple(expr_tuple) => Err(unsupported(expr_tuple, "tuple expression").into()),
        Expr::Unsafe(expr_unsafe) => Err(unsupported(expr_unsafe, "unsafe block").into()),
        Expr::Verbatim(token_stream) => {
            Err(unsupported(token_stream, "verbatim expression").into())
        }
        Expr::While(expr_while) => {
            execute_while_expression(context, scope_path, expr_while, expected_type)
        }
        Expr::Yield(expr_yield) => Err(unsupported(expr_yield, "yield expression").into()),
        other => Err(unsupported(other, "unknown expression kind").into()),
    };
    result?.check_type(expected_type, expr)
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
            resolve_path_as_type(context, scope_path, &path.path)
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
    register_impls_fns_consts(context, scope_path, items.iter())?;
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
                let definition = EnumDefinition::parse(context, scope_path, item_enum)?;
                context
                    .scopes
                    .get_mut(scope_path)?
                    .type_namespace
                    .add(&item_enum.ident, definition.clone())?;

                let enum_scope_path =
                    scope_path.join(ScopePathComponent::Type(item_enum.ident.clone()));
                let enum_scope = context.scopes.get_mut(&enum_scope_path)?;
                for variant in definition.variants_by_declaration_order() {
                    let variant = EnumVariantDefinition::new(definition.clone(), variant.clone());
                    enum_scope
                        .type_namespace
                        .add(variant.ident(), variant.clone())?;
                    if let Some(value_item) = variant.as_value_namespace_item() {
                        enum_scope
                            .value_namespace
                            .add(variant.ident(), value_item)?;
                    }
                }
            }
            syn::Item::Struct(item_struct) => {
                let struct_ = StructDefinition::parse(context, scope_path, item_struct)?;
                if let Some(value_item) = struct_.as_value_namespace_item() {
                    context
                        .scopes
                        .get_mut(scope_path)?
                        .value_namespace
                        .add(&item_struct.ident, value_item)?;
                }
                context
                    .scopes
                    .get_mut(scope_path)?
                    .type_namespace
                    .add(&item_struct.ident, struct_)?;
            }
            syn::Item::Impl(_) | syn::Item::Fn(_) | syn::Item::Const(_) => {
                // Will be handled by `register_impls`
            }
            syn::Item::Mod(item_mod) => {
                let module_scope_path =
                    scope_path.join(ScopePathComponent::Module(item_mod.ident.clone()));
                context.scopes.get_mut(scope_path)?.type_namespace.add(
                    &item_mod.ident,
                    ModuleDefinition {
                        scope_path: module_scope_path,
                        syn_item: Some(item_mod.clone()),
                    },
                )?;
                let new_scope_path =
                    scope_path.join(ScopePathComponent::Module(item_mod.ident.clone()));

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
                        syn_item: Arc::new(item_trait.clone()),
                    },
                )?;
            }
            syn::Item::Use(item_use) => {
                // TODO: should be handled in `init_scopes`

                let prefix = ImportTargetPath {
                    starts_with_colon: item_use.leading_colon.is_some(),
                    segments: Vec::new(),
                    ends_with_wildcard: false,
                };
                let visibility = parse_visibility(context, scope_path, &item_use.vis)?;
                let parsed_imports = flatten_imports(&item_use.tree, false, &visibility, &prefix)?;

                let imports = &mut context.scopes.get_mut(scope_path)?.imports;
                let resolve_state: BTreeMap<_, _> = NamespaceKind::iter()
                    .map(|namespace| (namespace, ResolveState::Unknown))
                    .collect();
                for import in parsed_imports {
                    let ident = import.import_as().clone();
                    imports.named.push(Import {
                        target: import.path,
                        visibility: import.visibility,
                        ident,
                        resolve_state: resolve_state.clone(),
                    });
                }
            }
            _ => {
                debug!(?item, "unsupported item");
            }
        }
    }
    Ok(())
}

#[derive(Debug)]
struct NaiveImport {
    path: ImportTargetPath,
    visibility: Visibility,
    import_as: Ident,
}

impl NaiveImport {
    fn new(
        path: ImportTargetPath,
        visibility: Visibility,
        import_as: Option<Ident>,
        span: Span,
    ) -> anyhow::Result<Self> {
        let import_as = if let Some(import_as) = import_as {
            import_as
        } else {
            path.segments
                .last()
                .ok_or_else(|| {
                    Error::single(
                        ErrorId::UnnamedImport,
                        &span,
                        "imports need to be explicitly named".into(),
                        "unnamed import".into(),
                    )
                })?
                .clone()
        };

        if import_as == "self" {
            return Err(Error::single(
                ErrorId::UnnamedImport,
                &import_as,
                "imports need to be explicitly named".into(),
                "unnamed import".into(),
            )
            .into());
        }

        if path.starts_with_colon && path.segments.is_empty() {
            if path.ends_with_wildcard {
                return Err(Error::single(
                    ErrorId::ExternPreludeWildcardImport,
                    &span,
                    "cannot glob-import all possible crates".into(),
                    "wildcard import from extern prelude".into(),
                )
                .into());
            } else {
                return Err(Error::single(
                    ErrorId::ExternPreludeImport,
                    &span,
                    "extern prelude cannot be imported".into(),
                    "extern prelude import".into(),
                )
                .into());
            }
        }

        Ok(Self {
            path,
            visibility,
            import_as,
        })
    }

    pub fn import_as(&self) -> &Ident {
        &self.import_as
    }
}

fn flatten_imports(
    use_tree: &UseTree,
    in_group: bool,
    visibility: &Visibility,
    prefix: &ImportTargetPath,
) -> anyhow::Result<Vec<NaiveImport>> {
    match use_tree {
        UseTree::Path(path) => {
            let mut prefix = prefix.clone();
            prefix.segments.push(path.ident.clone());
            flatten_imports(&path.tree, false, visibility, &prefix)
        }
        UseTree::Name(name) => {
            let mut path = prefix.clone();
            if !(name.ident == "self" && in_group) {
                path.segments.push(name.ident.clone());
            }
            Ok(vec![NaiveImport::new(
                path,
                visibility.clone(),
                None,
                use_tree.span(),
            )?])
        }
        UseTree::Rename(rename) => {
            let mut path = prefix.clone();
            if !(rename.ident == "self" && in_group) {
                path.segments.push(rename.ident.clone());
            }
            Ok(vec![NaiveImport::new(
                path,
                visibility.clone(),
                Some(rename.rename.clone()),
                use_tree.span(),
            )?])
        }
        UseTree::Glob(_) => {
            let mut path = prefix.clone();
            path.ends_with_wildcard = true;
            Ok(vec![NaiveImport::new(
                path,
                visibility.clone(),
                None,
                use_tree.span(),
            )?])
        }
        UseTree::Group(group) => {
            let mut paths = Vec::new();
            for item in &group.items {
                let sub_paths = flatten_imports(item, true, visibility, prefix)?;
                paths.extend(sub_paths);
            }
            Ok(paths)
        }
    }
}

pub fn register_impls_fns_consts<'a>(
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
                    let resolved_trait_path =
                        resolve_path_as_trait(context, scope_path, trait_path)?;

                    let Some((parent_scope_path, ScopePathComponent::Trait(ident))) =
                        resolved_trait_path.split_last()
                    else {
                        bail!("invalid trait path: {resolved_trait_path:?}");
                    };
                    let resolved_trait = context
                        .scopes
                        .get(&parent_scope_path)?
                        .type_namespace
                        .get(&ident)
                        .context("missing trait definition")?
                        .as_trait()
                        .context("expected trait definition")?
                        .clone();

                    trait_impl = Some(TraitImpl {
                        type_: self_type.clone(),
                        trait_: resolved_trait,
                        methods: Vec::new(),
                    });
                }
                for impl_item in &item_impl.items {
                    match impl_item {
                        syn::ImplItem::Fn(impl_item_fn) => {
                            let first_arg = impl_item_fn.sig.inputs.first();
                            let Some(syn::FnArg::Receiver(receiver)) = first_arg else {
                                return Err(
                                    unsupported(impl_item_fn, "method without receiver").into()
                                );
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
                                    syn::FnArg::Typed(pt) => {
                                        syn_type_to_type(context, scope_path, &pt.ty)
                                    }
                                })
                                .collect::<anyhow::Result<Vec<_>>>()?;
                            let return_type = syn_return_type_to_type(
                                context,
                                scope_path,
                                &impl_item_fn.sig.output,
                            )?;
                            let method = Method {
                                self_type: self_type.clone(),
                                trait_: None,
                                has_receiver_argument: true,
                                name: impl_item_fn.sig.ident.clone(),
                                arguments: arguments_with_receiver,
                                return_type,
                                kind: MethodKind::Normal(Arc::new(item_fn)),
                            };

                            if let Some(trait_impl) = &mut trait_impl {
                                trait_impl.methods.push(method);
                            } else {
                                context.scopes.add_method(scope_path.package_id(), method)?;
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
                            if impl_item_const.ident == "_" {
                                return Err(Error::single(
                                    ErrorId::UnnamedConst,
                                    &impl_item_const.ident,
                                    "`const` items in this context need a name".into(),
                                    "`_` is not a valid name for this `const` item".into(),
                                )
                                .into());
                            }
                            let const_definition =
                                ConstDefinition::parse_impl(context, scope_path, impl_item_const)?;
                            let visibility =
                                parse_visibility(context, scope_path, &impl_item_const.vis)?;
                            let scope = context.scopes.get_mut(&type_scope)?;
                            scope.value_namespace_stage1.add(
                                &impl_item_const.ident,
                                ValueNamespaceStage1Item {
                                    visibility,
                                    kind: ValueNamespaceStage1ItemKind::Const {
                                        parent_scope: type_scope,
                                        ident: impl_item_const.ident.clone(),
                                    },
                                },
                            )?;
                            scope
                                .value_namespace
                                .add(&impl_item_const.ident, const_definition)?;
                        }

                        _ => {
                            return Err(unsupported(impl_item, "non-fn impl item").into());
                        }
                    };
                }
                if let Some(trait_impl) = trait_impl {
                    // TODO: check conformance to trait
                    context
                        .scopes
                        .add_trait_impl(scope_path.package_id(), trait_impl)?;
                }
            }
            syn::Item::Fn(item_fn) => {
                if !item_fn.sig.generics.params.is_empty() {
                    debug!("skipping generic function");
                    continue;
                }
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
                let function = FunctionDefinition::new(
                    item_fn.sig.ident.clone(),
                    item_fn.attrs.iter().any(|a| a.path().is_ident("test")),
                    FunctionImplementation::Normal(Box::new(item_fn.clone())),
                    FnType::new(arguments, return_type),
                    scope_path.clone(),
                );
                context
                    .scopes
                    .get_mut(scope_path)?
                    .value_namespace
                    .add(&item_fn.sig.ident, function)?;
            }
            syn::Item::Const(item_const) => {
                let const_definition = ConstDefinition::parse(context, scope_path, item_const)?;
                let value = execute_expression(
                    context,
                    scope_path,
                    const_definition.expr(),
                    Some(const_definition.type_()),
                )?;
                match value {
                    ExpressionOutput::Value(_) => {}
                    ExpressionOutput::Break(request) => {
                        return Err(request.break_outside_loop_error().into());
                    }
                    ExpressionOutput::Continue(request) => {
                        return Err(request.continue_outside_loop_error().into());
                    }
                    ExpressionOutput::Return(request) => {
                        return Err(request.return_outside_fn_error().into());
                    }
                }
                if item_const.ident != "_" {
                    context
                        .scopes
                        .get_mut(scope_path)?
                        .value_namespace
                        .add(&item_const.ident, const_definition)?;
                }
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
            type_::Type,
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
        execute_block(
            &mut interpreter.context,
            &path,
            &main_fn.block,
            Some(&Type::Unit),
        )?;
        Ok(())
    }
}
