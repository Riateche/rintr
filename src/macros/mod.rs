mod format_args;

use {
    crate::{Context, Result},
    proc_macro2::{Span, TokenStream},
    quote::{ToTokens, quote_spanned},
    syn::{Token, parse::Parser, punctuated::Punctuated},
};

/// The macros analysis implements natively, rather than by expansion.
///
/// Kept in step with `MacroExpression::new`. They are listed here because their bodies are
/// argument lists: a macro written inside one still has to be expanded, and nothing else
/// would ever look in there.
const NATIVE_MACROS: [&str; 3] = ["println", "assert", "assert_eq"];

pub fn expand_macros(ast: &mut syn::File) -> Result<()> {
    for item in &mut ast.items {
        expand_macros_in_item(item)?;
    }

    Ok(())
}

pub fn expand_macros_in_item(item: &mut syn::Item) -> Result<()> {
    match item {
        syn::Item::Const(item) => {
            expand_macros_in_generics(&mut item.generics)?;
            expand_macros_in_type(&mut item.ty)?;
            expand_macros_in_expression(&mut item.expr)?;
        }
        syn::Item::Enum(item) => {
            expand_macros_in_generics(&mut item.generics)?;
            for variant in &mut item.variants {
                expand_macros_in_fields(&mut variant.fields)?;
                if let Some((_, discriminant)) = &mut variant.discriminant {
                    expand_macros_in_expression(discriminant)?;
                }
            }
        }
        syn::Item::ExternCrate(_) => {}
        syn::Item::Fn(item) => {
            expand_macros_in_signature(&mut item.sig)?;
            if let Some(block) = &mut item.block {
                expand_macros_in_block(block)?;
            }
        }
        syn::Item::ForeignMod(item) => {
            for item in &mut item.items {
                match item {
                    syn::ForeignItem::Fn(item) => expand_macros_in_signature(&mut item.sig)?,
                    syn::ForeignItem::Static(item) => expand_macros_in_type(&mut item.ty)?,
                    syn::ForeignItem::Type(item) => expand_macros_in_generics(&mut item.generics)?,
                    syn::ForeignItem::Macro(_) => {
                        // TODO: expand macros
                    }
                    syn::ForeignItem::Verbatim(_) => {}
                    _ => {}
                }
            }
        }
        syn::Item::Impl(item) => {
            expand_macros_in_generics(&mut item.generics)?;
            if let Some((path, _)) = &mut item.trait_ {
                expand_macros_in_path(path)?;
            }
            expand_macros_in_type(&mut item.self_ty)?;
            for item in &mut item.items {
                match item {
                    syn::ImplItem::Const(item) => {
                        expand_macros_in_generics(&mut item.generics)?;
                        expand_macros_in_type(&mut item.ty)?;
                        expand_macros_in_expression(&mut item.expr)?;
                    }
                    syn::ImplItem::Fn(item) => {
                        expand_macros_in_signature(&mut item.sig)?;
                        expand_macros_in_block(&mut item.block)?;
                    }
                    syn::ImplItem::Type(item) => {
                        expand_macros_in_generics(&mut item.generics)?;
                        expand_macros_in_type(&mut item.ty)?;
                    }
                    syn::ImplItem::Macro(_) => {
                        // TODO: expand macros
                    }
                    syn::ImplItem::Verbatim(_) => {}
                    _ => {}
                }
            }
        }
        syn::Item::Macro(_) => {
            // TODO: expand macros
        }
        syn::Item::Mod(item) => {
            if let Some((_, items)) = &mut item.content {
                for item in items {
                    expand_macros_in_item(item)?;
                }
            }
        }
        syn::Item::Static(item) => {
            expand_macros_in_type(&mut item.ty)?;
            expand_macros_in_expression(&mut item.expr)?;
        }
        syn::Item::Struct(item) => {
            expand_macros_in_generics(&mut item.generics)?;
            expand_macros_in_fields(&mut item.fields)?;
        }
        syn::Item::Trait(item) => {
            expand_macros_in_generics(&mut item.generics)?;
            for supertrait in &mut item.supertraits {
                expand_macros_in_type_param_bound(supertrait)?;
            }
            for item in &mut item.items {
                match item {
                    syn::TraitItem::Const(item) => {
                        expand_macros_in_generics(&mut item.generics)?;
                        expand_macros_in_type(&mut item.ty)?;
                        if let Some((_, default)) = &mut item.default {
                            expand_macros_in_expression(default)?;
                        }
                    }
                    syn::TraitItem::Fn(item) => {
                        expand_macros_in_signature(&mut item.sig)?;
                        if let Some(default) = &mut item.default {
                            expand_macros_in_block(default)?;
                        }
                    }
                    syn::TraitItem::Type(item) => {
                        expand_macros_in_generics(&mut item.generics)?;
                        for bound in &mut item.bounds {
                            expand_macros_in_type_param_bound(bound)?;
                        }
                        if let Some((_, default)) = &mut item.default {
                            expand_macros_in_type(default)?;
                        }
                    }
                    syn::TraitItem::Macro(_) => {
                        // TODO: expand macros
                    }
                    syn::TraitItem::Verbatim(_) => {}
                    _ => {}
                }
            }
        }
        syn::Item::TraitAlias(item) => {
            expand_macros_in_generics(&mut item.generics)?;
            for bound in &mut item.bounds {
                expand_macros_in_type_param_bound(bound)?;
            }
        }
        syn::Item::Type(item) => {
            expand_macros_in_generics(&mut item.generics)?;
            expand_macros_in_type(&mut item.ty)?;
        }
        syn::Item::Union(item) => {
            expand_macros_in_generics(&mut item.generics)?;
            for field in &mut item.fields.named {
                expand_macros_in_type(&mut field.ty)?;
            }
        }
        syn::Item::Use(_) => {}
        syn::Item::Verbatim(_) => {}
        _ => {}
    }
    Ok(())
}

pub fn expand_macros_in_type(type_: &mut syn::Type) -> Result<()> {
    match type_ {
        syn::Type::Array(type_) => {
            expand_macros_in_type(&mut type_.elem)?;
            expand_macros_in_expression(&mut type_.len)?;
        }
        syn::Type::FnPtr(type_) => {
            if let Some(lifetimes) = &mut type_.lifetimes {
                expand_macros_in_bound_lifetimes(lifetimes)?;
            }
            for input in &mut type_.inputs {
                expand_macros_in_type(&mut input.ty)?;
            }
            expand_macros_in_return_type(&mut type_.output)?;
        }
        syn::Type::Group(type_) => expand_macros_in_type(&mut type_.elem)?,
        syn::Type::ImplTrait(type_) => {
            for bound in &mut type_.bounds {
                expand_macros_in_type_param_bound(bound)?;
            }
        }
        syn::Type::Infer(_) => {}
        syn::Type::Macro(_) => {
            // TODO: expand macros
        }
        syn::Type::Never(_) => {}
        syn::Type::Paren(type_) => expand_macros_in_type(&mut type_.elem)?,
        syn::Type::Pattern(type_) => expand_macros_in_type(&mut type_.ty)?,
        syn::Type::Path(type_) => {
            expand_macros_in_qself(&mut type_.qself)?;
            expand_macros_in_path(&mut type_.path)?;
        }
        syn::Type::Ptr(type_) => expand_macros_in_type(&mut type_.elem)?,
        syn::Type::Reference(type_) => expand_macros_in_type(&mut type_.elem)?,
        syn::Type::Slice(type_) => expand_macros_in_type(&mut type_.elem)?,
        syn::Type::TraitObject(type_) => {
            for bound in &mut type_.bounds {
                expand_macros_in_type_param_bound(bound)?;
            }
        }
        syn::Type::Tuple(type_) => {
            for elem in &mut type_.elems {
                expand_macros_in_type(elem)?;
            }
        }
        syn::Type::Verbatim(_) => {}
        _ => {}
    }
    Ok(())
}

pub fn expand_macros_in_expression(expr: &mut syn::Expr) -> Result<()> {
    match expr {
        syn::Expr::Array(expr) => {
            for elem in &mut expr.elems {
                expand_macros_in_expression(elem)?;
            }
        }
        syn::Expr::Assign(expr) => {
            expand_macros_in_expression(&mut expr.left)?;
            expand_macros_in_expression(&mut expr.right)?;
        }
        syn::Expr::Async(expr) => expand_macros_in_block(&mut expr.block)?,
        syn::Expr::Await(expr) => expand_macros_in_expression(&mut expr.base)?,
        syn::Expr::Binary(expr) => {
            expand_macros_in_expression(&mut expr.left)?;
            expand_macros_in_expression(&mut expr.right)?;
        }
        syn::Expr::Block(expr) => expand_macros_in_block(&mut expr.block)?,
        syn::Expr::Break(expr) => {
            if let Some(expr) = &mut expr.expr {
                expand_macros_in_expression(expr)?;
            }
        }
        syn::Expr::Call(expr) => {
            expand_macros_in_expression(&mut expr.func)?;
            for arg in &mut expr.args {
                expand_macros_in_expression(arg)?;
            }
        }
        syn::Expr::Cast(expr) => {
            expand_macros_in_expression(&mut expr.expr)?;
            expand_macros_in_type(&mut expr.ty)?;
        }
        syn::Expr::Closure(expr) => {
            if let Some(lifetimes) = &mut expr.lifetimes {
                expand_macros_in_bound_lifetimes(lifetimes)?;
            }
            for input in &mut expr.inputs {
                expand_macros_in_pattern(input)?;
            }
            expand_macros_in_return_type(&mut expr.output)?;
            expand_macros_in_expression(&mut expr.body)?;
        }
        syn::Expr::Const(expr) => expand_macros_in_block(&mut expr.block)?,
        syn::Expr::Continue(_) => {}
        syn::Expr::Field(expr) => expand_macros_in_expression(&mut expr.base)?,
        syn::Expr::ForLoop(expr) => {
            expand_macros_in_pattern(&mut expr.pat)?;
            expand_macros_in_expression(&mut expr.expr)?;
            expand_macros_in_block(&mut expr.body)?;
        }
        syn::Expr::Group(expr) => expand_macros_in_expression(&mut expr.expr)?,
        syn::Expr::If(expr) => {
            expand_macros_in_expression(&mut expr.cond)?;
            expand_macros_in_block(&mut expr.then_branch)?;
            if let Some((_, else_branch)) = &mut expr.else_branch {
                expand_macros_in_expression(else_branch)?;
            }
        }
        syn::Expr::Index(expr) => {
            expand_macros_in_expression(&mut expr.expr)?;
            expand_macros_in_expression(&mut expr.index)?;
        }
        syn::Expr::Infer(_) => {}
        syn::Expr::Let(expr) => {
            expand_macros_in_pattern(&mut expr.pat)?;
            expand_macros_in_expression(&mut expr.expr)?;
        }
        syn::Expr::Lit(_) => {}
        syn::Expr::Loop(expr) => expand_macros_in_block(&mut expr.body)?,
        syn::Expr::Macro(macro_) => {
            // TODO: expand the macros we do not implement yet
            if let Some(expanded) = expand_macro(&macro_.mac)? {
                *expr = syn::parse2(expanded).context(
                    crate::ErrorLevel::Detailed,
                    "failed to parse expanded macro as expression",
                )?;
                // The expansion carries the invocation's arguments, which may hold macros of
                // their own. Recursion is bounded by how deeply they nest, because nothing
                // expands to another invocation of itself.
                expand_macros_in_expression(expr)?;
            } else {
                expand_macros_in_macro_arguments(&mut macro_.mac)?;
            }
        }
        syn::Expr::Match(expr) => {
            expand_macros_in_expression(&mut expr.expr)?;
            for arm in &mut expr.arms {
                expand_macros_in_pattern(&mut arm.pat)?;
                expand_macros_in_expression(&mut arm.body)?;
            }
        }
        syn::Expr::MethodCall(expr) => {
            expand_macros_in_expression(&mut expr.receiver)?;
            if let Some(turbofish) = &mut expr.turbofish {
                expand_macros_in_angle_bracketed_generic_arguments(turbofish)?;
            }
            for arg in &mut expr.args {
                expand_macros_in_expression(arg)?;
            }
        }
        syn::Expr::Paren(expr) => expand_macros_in_expression(&mut expr.expr)?,
        syn::Expr::Path(expr) => {
            expand_macros_in_qself(&mut expr.qself)?;
            expand_macros_in_path(&mut expr.path)?;
        }
        syn::Expr::Range(expr) => {
            if let Some(start) = &mut expr.start {
                expand_macros_in_expression(start)?;
            }
            if let Some(end) = &mut expr.end {
                expand_macros_in_expression(end)?;
            }
        }
        syn::Expr::RawAddr(expr) => expand_macros_in_expression(&mut expr.expr)?,
        syn::Expr::Reference(expr) => expand_macros_in_expression(&mut expr.expr)?,
        syn::Expr::Repeat(expr) => {
            expand_macros_in_expression(&mut expr.expr)?;
            expand_macros_in_expression(&mut expr.len)?;
        }
        syn::Expr::Return(expr) => {
            if let Some(expr) = &mut expr.expr {
                expand_macros_in_expression(expr)?;
            }
        }
        syn::Expr::Struct(expr) => {
            expand_macros_in_qself(&mut expr.qself)?;
            expand_macros_in_path(&mut expr.path)?;
            for field in &mut expr.fields {
                expand_macros_in_expression(&mut field.expr)?;
            }
            if let Some(rest) = &mut expr.rest {
                expand_macros_in_expression(rest)?;
            }
        }
        syn::Expr::Try(expr) => expand_macros_in_expression(&mut expr.expr)?,
        syn::Expr::TryBlock(expr) => expand_macros_in_block(&mut expr.block)?,
        syn::Expr::Tuple(expr) => {
            for elem in &mut expr.elems {
                expand_macros_in_expression(elem)?;
            }
        }
        syn::Expr::Unary(expr) => expand_macros_in_expression(&mut expr.expr)?,
        syn::Expr::Unsafe(expr) => expand_macros_in_block(&mut expr.block)?,
        syn::Expr::Verbatim(_) => {}
        syn::Expr::While(expr) => {
            expand_macros_in_expression(&mut expr.cond)?;
            expand_macros_in_block(&mut expr.body)?;
        }
        syn::Expr::Yield(expr) => {
            if let Some(expr) = &mut expr.expr {
                expand_macros_in_expression(expr)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn expand_macros_in_signature(signature: &mut syn::Signature) -> Result<()> {
    expand_macros_in_generics(&mut signature.generics)?;
    for input in &mut signature.inputs {
        match input {
            syn::FnArg::Receiver(receiver) => {
                if let syn::ReceiverKind::Typed(_, type_) = &mut receiver.kind {
                    expand_macros_in_type(type_)?;
                }
            }
            syn::FnArg::Typed(pat_type) => {
                expand_macros_in_pattern(&mut pat_type.pat)?;
                expand_macros_in_type(&mut pat_type.ty)?;
            }
        }
    }
    if let Some(variadic) = &mut signature.variadic {
        if let Some((pattern, _)) = &mut variadic.pat {
            expand_macros_in_pattern(pattern)?;
        }
    }
    expand_macros_in_return_type(&mut signature.output)?;
    Ok(())
}

pub fn expand_macros_in_pattern(pattern: &mut syn::Pat) -> Result<()> {
    match pattern {
        syn::Pat::Const(pattern) => expand_macros_in_block(&mut pattern.block)?,
        syn::Pat::Ident(pattern) => {
            if let Some((_, subpat)) = &mut pattern.subpat {
                expand_macros_in_pattern(subpat)?;
            }
        }
        syn::Pat::Lit(_) => {}
        syn::Pat::Macro(_) => {
            // TODO: expand macros
        }
        syn::Pat::Or(pattern) => {
            for case in &mut pattern.cases {
                expand_macros_in_pattern(case)?;
            }
        }
        syn::Pat::Paren(pattern) => expand_macros_in_pattern(&mut pattern.pat)?,
        syn::Pat::Guard(pattern) => {
            expand_macros_in_pattern(&mut pattern.pat)?;
            expand_macros_in_expression(&mut pattern.guard)?;
        }
        syn::Pat::Path(pattern) => {
            expand_macros_in_qself(&mut pattern.qself)?;
            expand_macros_in_path(&mut pattern.path)?;
        }
        syn::Pat::Range(pattern) => {
            if let Some(start) = &mut pattern.start {
                expand_macros_in_expression(start)?;
            }
            if let Some(end) = &mut pattern.end {
                expand_macros_in_expression(end)?;
            }
        }
        syn::Pat::Reference(pattern) => expand_macros_in_pattern(&mut pattern.pat)?,
        syn::Pat::Rest(_) => {}
        syn::Pat::Slice(pattern) => {
            for elem in &mut pattern.elems {
                expand_macros_in_pattern(elem)?;
            }
        }
        syn::Pat::Struct(pattern) => {
            expand_macros_in_qself(&mut pattern.qself)?;
            expand_macros_in_path(&mut pattern.path)?;
            for field in &mut pattern.fields {
                expand_macros_in_pattern(&mut field.pat)?;
            }
        }
        syn::Pat::Tuple(pattern) => {
            for elem in &mut pattern.elems {
                expand_macros_in_pattern(elem)?;
            }
        }
        syn::Pat::TupleStruct(pattern) => {
            expand_macros_in_qself(&mut pattern.qself)?;
            expand_macros_in_path(&mut pattern.path)?;
            for elem in &mut pattern.elems {
                expand_macros_in_pattern(elem)?;
            }
        }
        syn::Pat::Type(pattern) => {
            expand_macros_in_pattern(&mut pattern.pat)?;
            expand_macros_in_type(&mut pattern.ty)?;
        }
        syn::Pat::Verbatim(_) => {}
        syn::Pat::Wild(_) => {}
        _ => {}
    }
    Ok(())
}

pub fn expand_macros_in_block(block: &mut syn::Block) -> Result<()> {
    for statement in &mut block.stmts {
        expand_macros_in_statement(statement)?;
    }
    Ok(())
}

pub fn expand_macros_in_statement(statement: &mut syn::Stmt) -> Result<()> {
    match statement {
        syn::Stmt::Local(local) => {
            expand_macros_in_pattern(&mut local.pat)?;
            if let Some(init) = &mut local.init {
                expand_macros_in_expression(&mut init.expr)?;
                if let Some((_, diverge)) = &mut init.diverge {
                    expand_macros_in_expression(diverge)?;
                }
            }
        }
        syn::Stmt::Item(item) => expand_macros_in_item(item)?,
        syn::Stmt::Expr(expr, _) => expand_macros_in_expression(expr)?,
        // A macro call with a semicolon is a statement of its own rather than an
        // expression, which is the shape every `println!(..);` in a body takes.
        syn::Stmt::Macro(statement_macro) => {
            if let Some(expanded) = expand_macro(&statement_macro.mac)? {
                let expr = syn::parse2(expanded).context(
                    crate::ErrorLevel::Detailed,
                    "failed to parse expanded macro as expression",
                )?;
                let semi = statement_macro.semi_token.clone();
                *statement = syn::Stmt::Expr(expr, semi);
                expand_macros_in_statement(statement)?;
            } else {
                expand_macros_in_macro_arguments(&mut statement_macro.mac)?;
            }
        }
    }
    Ok(())
}

pub fn expand_macros_in_generics(generics: &mut syn::Generics) -> Result<()> {
    for param in &mut generics.params {
        expand_macros_in_generic_param(param)?;
    }
    if let Some(where_clause) = &mut generics.where_clause {
        for predicate in &mut where_clause.predicates {
            match predicate {
                syn::WherePredicate::Lifetime(_) => {}
                syn::WherePredicate::Type(predicate) => {
                    if let Some(lifetimes) = &mut predicate.lifetimes {
                        expand_macros_in_bound_lifetimes(lifetimes)?;
                    }
                    expand_macros_in_type(&mut predicate.bounded_ty)?;
                    for bound in &mut predicate.bounds {
                        expand_macros_in_type_param_bound(bound)?;
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

pub fn expand_macros_in_generic_param(param: &mut syn::GenericParam) -> Result<()> {
    match param {
        syn::GenericParam::Lifetime(_) => {}
        syn::GenericParam::Type(param) => {
            for bound in &mut param.bounds {
                expand_macros_in_type_param_bound(bound)?;
            }
            if let Some((_, default)) = &mut param.default {
                expand_macros_in_type(default)?;
            }
        }
        syn::GenericParam::Const(param) => {
            expand_macros_in_type(&mut param.ty)?;
            if let Some((_, default)) = &mut param.default {
                expand_macros_in_expression(default)?;
            }
        }
    }
    Ok(())
}

pub fn expand_macros_in_bound_lifetimes(lifetimes: &mut syn::BoundLifetimes) -> Result<()> {
    for param in &mut lifetimes.lifetimes {
        expand_macros_in_generic_param(param)?;
    }
    Ok(())
}

pub fn expand_macros_in_type_param_bound(bound: &mut syn::TypeParamBound) -> Result<()> {
    match bound {
        syn::TypeParamBound::Trait(bound) => {
            if let Some(lifetimes) = &mut bound.lifetimes {
                expand_macros_in_bound_lifetimes(lifetimes)?;
            }
            expand_macros_in_path(&mut bound.path)?;
        }
        syn::TypeParamBound::Lifetime(_) => {}
        syn::TypeParamBound::PreciseCapture(_) => {}
        syn::TypeParamBound::Verbatim(_) => {}
        _ => {}
    }
    Ok(())
}

pub fn expand_macros_in_path(path: &mut syn::Path) -> Result<()> {
    for segment in &mut path.segments {
        match &mut segment.arguments {
            syn::PathArguments::None => {}
            syn::PathArguments::AngleBracketed(arguments) => {
                expand_macros_in_angle_bracketed_generic_arguments(arguments)?;
            }
            syn::PathArguments::Parenthesized(arguments) => {
                for input in &mut arguments.inputs {
                    expand_macros_in_type(&mut input.ty)?;
                }
                expand_macros_in_return_type(&mut arguments.output)?;
            }
        }
    }
    Ok(())
}

pub fn expand_macros_in_angle_bracketed_generic_arguments(
    arguments: &mut syn::AngleBracketedGenericArguments,
) -> Result<()> {
    for argument in &mut arguments.args {
        match argument {
            syn::GenericArgument::Lifetime(_) => {}
            syn::GenericArgument::Type(type_) => expand_macros_in_type(type_)?,
            syn::GenericArgument::Const(expr) => expand_macros_in_expression(expr)?,
            syn::GenericArgument::AssocType(argument) => {
                if let Some(generics) = &mut argument.generics {
                    expand_macros_in_angle_bracketed_generic_arguments(generics)?;
                }
                expand_macros_in_type(&mut argument.ty)?;
            }
            syn::GenericArgument::AssocConst(argument) => {
                if let Some(generics) = &mut argument.generics {
                    expand_macros_in_angle_bracketed_generic_arguments(generics)?;
                }
                expand_macros_in_expression(&mut argument.value)?;
            }
            syn::GenericArgument::Constraint(argument) => {
                if let Some(generics) = &mut argument.generics {
                    expand_macros_in_angle_bracketed_generic_arguments(generics)?;
                }
                for bound in &mut argument.bounds {
                    expand_macros_in_type_param_bound(bound)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn expand_macros_in_qself(qself: &mut Option<syn::QSelf>) -> Result<()> {
    if let Some(qself) = qself {
        expand_macros_in_type(&mut qself.ty)?;
    }
    Ok(())
}

pub fn expand_macros_in_return_type(return_type: &mut syn::ReturnType) -> Result<()> {
    match return_type {
        syn::ReturnType::Default => {}
        syn::ReturnType::Type(_, type_) => expand_macros_in_type(type_)?,
    }
    Ok(())
}

pub fn expand_macros_in_fields(fields: &mut syn::Fields) -> Result<()> {
    for field in fields.iter_mut() {
        expand_macros_in_type(&mut field.ty)?;
    }
    Ok(())
}

/// Expand one macro invocation, or leave it to analysis if we do not implement it.
///
/// Expansion happens straight after parsing, so nothing here may depend on a type: this is
/// the same point in the pipeline at which `rustc` lowers `format_args!`, and for the same
/// reason -- the format string decides the shape of the expansion all by itself.
pub fn expand_macro(macro_: &syn::Macro) -> Result<Option<TokenStream>> {
    // The path's last segment, rather than the whole invocation: the generated tokens all
    // take this span, and `Spanned::span` on the invocation would walk its token stream.
    let Some(name) = macro_.path.segments.last() else {
        return Ok(None);
    };
    let span: Span = name.ident.span().clone();
    // `alloc::__export::format_args` is the path `format!` expands to.
    if (macro_.path.leading_colon.is_none() && name.ident == "format_args")
        || is_absolute_path(&macro_.path, &["alloc", "__export", "format_args"])
    {
        return Ok(Some(format_args::expand(macro_, span)?));
    }
    if macro_.path.is_ident("format") {
        return Ok(Some(expand_format(macro_, span)));
    }

    Ok(None)
}

/// `alloc::format!`, as declared, with `$crate` as `::alloc`: the bundled `alloc` comes with
/// its own invocations already expanded, so an invocation reaching us is never from inside it.
fn expand_format(macro_: &syn::Macro, span: Span) -> TokenStream {
    let arguments = &macro_.tokens;
    quote_spanned! { span =>
        ::alloc::__export::must_use({
            ::alloc::fmt::format(::alloc::__export::format_args!(#arguments))
        })
    }
}

/// Whether `path` is `::segments[0]::segments[1]::..`, with no generic arguments.
fn is_absolute_path(path: &syn::Path, segments: &[&str]) -> bool {
    path.leading_colon.is_some()
        && path.segments.len() == segments.len()
        && path
            .segments
            .iter()
            .zip(segments)
            .all(|(segment, name)| segment.ident == name && segment.arguments.is_none())
}

/// Expand the macros written inside the arguments of a macro we do not expand ourselves.
///
/// Only for [`NATIVE_MACROS`]: their bodies are comma-separated expressions, so the tokens
/// can be parsed, rewritten and put back. Doing this to an arbitrary macro would mangle
/// every body that is not an argument list.
fn expand_macros_in_macro_arguments(macro_: &mut syn::Macro) -> Result<()> {
    if !NATIVE_MACROS.iter().any(|name| macro_.path.is_ident(name)) {
        return Ok(());
    }
    // A body that does not parse is analysis's diagnostic to report, against the tokens as
    // they were written.
    let Ok(mut arguments) =
        Punctuated::<syn::Expr, Token![,]>::parse_terminated.parse2(macro_.tokens.clone())
    else {
        return Ok(());
    };
    for argument in &mut arguments {
        expand_macros_in_expression(argument)?;
    }
    macro_.tokens = arguments.to_token_stream();
    Ok(())
}
