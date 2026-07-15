use {
    crate::{
        CORE_PACKAGE_ID,
        context::InterpreterContext,
        error::{Error, ErrorId, unsupported},
        executor::{ExpressionOutput, call_function, execute_expression},
        operators::WELL_KNOWN_TRAITS,
        package_id::LANGUAGE_PRELUDE_PACKAGE_ID,
        pass_control_flow,
        scope_path::ScopePath,
        type_::TypeHint,
        value::{DeferredDeref, ValueBox},
    },
    anyhow::{Context, bail},
    indexmap::IndexMap,
    syn::{ExprUnary, spanned::Spanned},
};

pub fn execute_unary_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprUnary,
) -> anyhow::Result<ExpressionOutput> {
    let source_expr = pass_control_flow!(execute_expression(
        context,
        scope_path,
        &expr.expr,
        &TypeHint::Infer
    )?);
    if matches!(expr.op, syn::UnOp::Deref(_)) {
        return Ok(ExpressionOutput::Value(ValueBox::new(DeferredDeref::new(
            source_expr,
        ))));
    }

    let (trait_path, method_name) = match expr.op {
        syn::UnOp::Deref(_) => unreachable!(),
        syn::UnOp::Not(_) => (&WELL_KNOWN_TRAITS.not, "not"),
        syn::UnOp::Neg(_) => (&WELL_KNOWN_TRAITS.neg, "neg"),
        _ => {
            bail!(unsupported(&expr.op, "binary operation"));
        }
    };
    let trait_path = trait_path.clone();

    // TODO: unite with trait method call code
    let receiver_owner_package = source_expr.type_().owner_package();
    let mut possible_packages = vec![receiver_owner_package];
    if receiver_owner_package == &*LANGUAGE_PRELUDE_PACKAGE_ID {
        possible_packages.push(&*CORE_PACKAGE_ID);
    }
    let mut trait_impl = None;
    for package in possible_packages {
        if let Some(v) = context
            .scopes
            .trait_impls(package, source_expr.type_())?
            .find(|impl_| impl_.trait_path() == &trait_path)
        {
            trait_impl = Some(v);
            break;
        }
    }
    let trait_impl = trait_impl.ok_or_else(|| {
        Error::new(
            ErrorId::MissingOperatorTraitImplementation,
            &expr.op,
            format!(
                "trait `{}` is not implemented for {}",
                trait_path.ident,
                source_expr.type_().description_for_error()
            ),
            "unsupported operator",
        )
    })?;
    let trait_impl = trait_impl.resolved(context)?;
    // Missing method here is an internal error because normally we'll validate the impl
    // before adding it to `package.trait_impls`. It's not implemented right now though.
    let method = trait_impl
        .items()
        .iter()
        .filter_map(|item| item.as_method())
        .find(|m| m.ident() == method_name)
        .with_context(|| {
            format!(
                "missing method {:?} in well known trait {:?}",
                method_name, trait_path.ident
            )
        })?;

    let args = vec![(expr.expr.span(), source_expr)];
    call_function(
        context,
        method.as_function(),
        IndexMap::new(),
        args,
        &expr.span(),
    )
    .map(ExpressionOutput::Value)
}
