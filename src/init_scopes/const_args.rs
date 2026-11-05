//! Finding the anonymous consts written inside a type.
//!
//! An array length (`[T; LEN]`) and a const generic argument (`S<ARG>`) are expressions in
//! type position, and Rust evaluates each as an anonymous const: it may be a call, an
//! operator, a block, and it may declare items -- `S<{ struct X; impl X { .. } X::N }>` is
//! legal. So each needs a body built the same way a `const` item's initializer does, and a
//! body can only be built here, while scope initialization still holds `&mut`.
//!
//! Nothing else walks a type at this stage -- a type is resolved lazily, much later, from an
//! immutable [`Definitions`](crate::packages::Definitions) -- so this is the one place these
//! expressions are reachable. Every type that a later stage resolves has to be walked here,
//! under the same scope path that stage will resolve it in, or the evaluator finds no body.

use {
    crate::{
        context::InterpreterContext, definitions::unwrap_const_arg_expr, error::Result,
        scope_path::ScopePath, scoped::build_expr,
    },
    std::sync::Arc,
};

/// Build the body of every anonymous const inside `type_`, as part of `scope_path`.
pub fn prepare_const_args_in_type(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    type_: &syn::Type,
) -> Result<()> {
    match type_ {
        syn::Type::Array(type_) => {
            prepare_const_args_in_type(context, scope_path, &type_.elem)?;
            prepare_const_arg(context, scope_path, &type_.len)?;
        }
        syn::Type::Group(type_) => prepare_const_args_in_type(context, scope_path, &type_.elem)?,
        syn::Type::Paren(type_) => prepare_const_args_in_type(context, scope_path, &type_.elem)?,
        syn::Type::Pattern(type_) => {
            prepare_const_args_in_type(context, scope_path, &type_.ty)?;
            prepare_const_args_in_type_pattern(context, scope_path, &type_.pat)?;
        }
        syn::Type::Ptr(type_) => prepare_const_args_in_type(context, scope_path, &type_.elem)?,
        syn::Type::Reference(type_) => {
            prepare_const_args_in_type(context, scope_path, &type_.elem)?;
        }
        syn::Type::Slice(type_) => prepare_const_args_in_type(context, scope_path, &type_.elem)?,
        syn::Type::Tuple(type_) => {
            for type_ in &type_.elems {
                prepare_const_args_in_type(context, scope_path, type_)?;
            }
        }
        syn::Type::FnPtr(type_) => {
            for argument in &type_.inputs {
                prepare_const_args_in_type(context, scope_path, &argument.ty)?;
            }
            prepare_const_args_in_return_type(context, scope_path, &type_.output)?;
        }
        syn::Type::Path(type_) => {
            if let Some(qself) = &type_.qself {
                prepare_const_args_in_type(context, scope_path, &qself.ty)?;
            }
            prepare_const_args_in_path(context, scope_path, &type_.path)?;
        }
        syn::Type::ImplTrait(type_) => {
            prepare_const_args_in_bounds(context, scope_path, &type_.bounds)?;
        }
        syn::Type::TraitObject(type_) => {
            prepare_const_args_in_bounds(context, scope_path, &type_.bounds)?;
        }
        // No type inside, so nothing to find.
        syn::Type::Infer(_)
        | syn::Type::Macro(_)
        | syn::Type::Never(_)
        | syn::Type::Verbatim(_) => {}
        _ => {}
    }
    Ok(())
}

/// The same, for the bounds of a pattern type's pattern: `1..`, `..-1 | 0..`.
fn prepare_const_args_in_type_pattern(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    pattern: &syn::TyPat,
) -> Result<()> {
    match pattern {
        syn::TyPat::Range(range) => {
            for bound in range.start.iter().chain(&range.end) {
                prepare_const_arg(context, scope_path, &bound.expr)?;
            }
        }
        syn::TyPat::Or(or) => {
            for case in &or.cases {
                prepare_const_args_in_type_pattern(context, scope_path, case)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// The same, for a `-> T` that may be absent.
pub fn prepare_const_args_in_return_type(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    return_type: &syn::ReturnType,
) -> Result<()> {
    match return_type {
        syn::ReturnType::Default => Ok(()),
        syn::ReturnType::Type(_arrow, type_) => {
            prepare_const_args_in_type(context, scope_path, type_)
        }
    }
}

/// The same, for the generic arguments of a path -- in a type, or as a turbofish.
pub fn prepare_const_args_in_path(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    path: &syn::Path,
) -> Result<()> {
    for segment in &path.segments {
        match &segment.arguments {
            syn::PathArguments::None => {}
            syn::PathArguments::AngleBracketed(arguments) => {
                prepare_const_args_in_generic_arguments(context, scope_path, arguments)?;
            }
            syn::PathArguments::Parenthesized(arguments) => {
                for argument in &arguments.inputs {
                    prepare_const_args_in_type(context, scope_path, &argument.ty)?;
                }
                prepare_const_args_in_return_type(context, scope_path, &arguments.output)?;
            }
        }
    }
    Ok(())
}

/// The same, for one angle-bracketed argument list, as a turbofish is.
pub fn prepare_const_args_in_generic_arguments(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    arguments: &syn::AngleBracketedGenericArguments,
) -> Result<()> {
    for argument in &arguments.args {
        match argument {
            syn::GenericArgument::Const(expr) => prepare_const_arg(context, scope_path, expr)?,
            // A const argument that is a bare path parses as a type, so a type argument can
            // be one too.
            syn::GenericArgument::Type(type_) => {
                prepare_const_args_in_type(context, scope_path, type_)?;
            }
            syn::GenericArgument::AssocType(binding) => {
                prepare_const_args_in_type(context, scope_path, &binding.ty)?;
            }
            syn::GenericArgument::AssocConst(binding) => {
                prepare_const_arg(context, scope_path, &binding.value)?;
            }
            syn::GenericArgument::Constraint(constraint) => {
                prepare_const_args_in_bounds(context, scope_path, &constraint.bounds)?;
            }
            syn::GenericArgument::Lifetime(_) => {}
            _ => {}
        }
    }
    Ok(())
}

/// The same, for a list of trait or lifetime bounds.
pub fn prepare_const_args_in_bounds(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    bounds: &syn::punctuated::Punctuated<syn::TypeParamBound, syn::Token![+]>,
) -> Result<()> {
    for bound in bounds {
        if let syn::TypeParamBound::Trait(bound) = bound {
            prepare_const_args_in_path(context, scope_path, &bound.path)?;
        }
    }
    Ok(())
}

/// The same, for everything an item's generics declare: a bound, a default, a `where` clause.
///
/// A const parameter's own type is in here too (`<const N: usize>`), which is a type a later
/// stage resolves like any other.
pub fn prepare_const_args_in_generics(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    generics: &syn::Generics,
) -> Result<()> {
    for param in &generics.params {
        match param {
            syn::GenericParam::Type(param) => {
                prepare_const_args_in_bounds(context, scope_path, &param.bounds)?;
                if let Some((_eq, default)) = &param.default {
                    prepare_const_args_in_type(context, scope_path, default)?;
                }
            }
            syn::GenericParam::Const(param) => {
                prepare_const_args_in_type(context, scope_path, &param.ty)?;
                if let Some((_eq, default)) = &param.default {
                    prepare_const_arg(context, scope_path, default)?;
                }
            }
            syn::GenericParam::Lifetime(_) => {}
        }
    }
    if let Some(where_clause) = &generics.where_clause {
        for predicate in &where_clause.predicates {
            if let syn::WherePredicate::Type(predicate) = predicate {
                prepare_const_args_in_type(context, scope_path, &predicate.bounded_ty)?;
                prepare_const_args_in_bounds(context, scope_path, &predicate.bounds)?;
            }
        }
    }
    Ok(())
}

/// The same, for a function's signature: its generics, its inputs and its return type.
pub fn prepare_const_args_in_signature(
    context: &mut InterpreterContext,
    fn_scope_path: &ScopePath,
    signature: &syn::Signature,
) -> Result<()> {
    prepare_const_args_in_generics(context, fn_scope_path, &signature.generics)?;
    for argument in &signature.inputs {
        match argument {
            // The shorthand `self` and `&self` name no type that could hold a const argument.
            syn::FnArg::Receiver(receiver) => {
                if let syn::ReceiverKind::Typed(_colon, type_) = &receiver.kind {
                    prepare_const_args_in_type(context, fn_scope_path, type_)?;
                }
            }
            syn::FnArg::Typed(argument) => {
                prepare_const_args_in_type(context, fn_scope_path, &argument.ty)?;
            }
        }
    }
    prepare_const_args_in_return_type(context, fn_scope_path, &signature.output)
}

/// The same, for the types of a struct's, union's or enum variant's fields.
pub fn prepare_const_args_in_fields<'a>(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    fields: impl IntoIterator<Item = &'a syn::Field>,
) -> Result<()> {
    for field in fields {
        prepare_const_args_in_type(context, scope_path, &field.ty)?;
    }
    Ok(())
}

/// The same, for the types and paths a pattern names.
pub fn prepare_const_args_in_pattern(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    pattern: &syn::Pat,
) -> Result<()> {
    match pattern {
        syn::Pat::Type(pattern) => {
            prepare_const_args_in_pattern(context, scope_path, &pattern.pat)?;
            prepare_const_args_in_type(context, scope_path, &pattern.ty)?;
        }
        syn::Pat::Path(pattern) => {
            if let Some(qself) = &pattern.qself {
                prepare_const_args_in_type(context, scope_path, &qself.ty)?;
            }
            prepare_const_args_in_path(context, scope_path, &pattern.path)?;
        }
        syn::Pat::Struct(pattern) => {
            if let Some(qself) = &pattern.qself {
                prepare_const_args_in_type(context, scope_path, &qself.ty)?;
            }
            prepare_const_args_in_path(context, scope_path, &pattern.path)?;
            for field in &pattern.fields {
                prepare_const_args_in_pattern(context, scope_path, &field.pat)?;
            }
        }
        syn::Pat::TupleStruct(pattern) => {
            if let Some(qself) = &pattern.qself {
                prepare_const_args_in_type(context, scope_path, &qself.ty)?;
            }
            prepare_const_args_in_path(context, scope_path, &pattern.path)?;
            for pattern in &pattern.elems {
                prepare_const_args_in_pattern(context, scope_path, pattern)?;
            }
        }
        syn::Pat::Tuple(pattern) => {
            for pattern in &pattern.elems {
                prepare_const_args_in_pattern(context, scope_path, pattern)?;
            }
        }
        syn::Pat::Slice(pattern) => {
            for pattern in &pattern.elems {
                prepare_const_args_in_pattern(context, scope_path, pattern)?;
            }
        }
        syn::Pat::Or(pattern) => {
            for pattern in &pattern.cases {
                prepare_const_args_in_pattern(context, scope_path, pattern)?;
            }
        }
        syn::Pat::Ident(pattern) => {
            if let Some((_at, pattern)) = &pattern.subpat {
                prepare_const_args_in_pattern(context, scope_path, pattern)?;
            }
        }
        syn::Pat::Paren(pattern) => {
            prepare_const_args_in_pattern(context, scope_path, &pattern.pat)?;
        }
        // The guard is an expression: the match arm builds it, and that prepares its const
        // arguments.
        syn::Pat::Guard(pattern) => {
            prepare_const_args_in_pattern(context, scope_path, &pattern.pat)?;
        }
        syn::Pat::Reference(pattern) => {
            prepare_const_args_in_pattern(context, scope_path, &pattern.pat)?;
        }
        // A pattern with no type and no path inside it.
        syn::Pat::Const(_)
        | syn::Pat::Lit(_)
        | syn::Pat::Macro(_)
        | syn::Pat::Range(_)
        | syn::Pat::Rest(_)
        | syn::Pat::Verbatim(_)
        | syn::Pat::Wild(_) => {}
        _ => {}
    }
    Ok(())
}

/// The same, for the patterns a closure declares and the return type it names.
pub fn prepare_const_args_in_patterns(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    patterns: &syn::punctuated::Punctuated<syn::Pat, syn::Token![,]>,
) -> Result<()> {
    for pattern in patterns {
        prepare_const_args_in_pattern(context, scope_path, pattern)?;
    }
    Ok(())
}

/// Build one anonymous const's body and park it on its package.
///
/// Stored under the expression the evaluator will hold, which is the one
/// [`unwrap_const_arg_expr`] leaves: the evaluator peels the same wrappers off before it
/// looks a body up, so both sides have to peel them the same way.
pub fn prepare_const_arg(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &syn::Expr,
) -> Result<()> {
    let expr = unwrap_const_arg_expr(expr);
    // A literal or a bare path never reaches the evaluator -- `evaluate_const_param_expr`
    // answers both without a body -- and a bare path is also by far the most common const
    // argument there is, so building a body for one would be pure waste.
    if matches!(
        expr,
        syn::Expr::Lit(_) | syn::Expr::Path(_) | syn::Expr::Infer(_)
    ) {
        return Ok(());
    }
    let body = Arc::new(build_expr(context, scope_path, expr)?);
    context
        .scopes
        .add_const_arg_body(scope_path.clone(), Arc::new(expr.clone()), body)
}
