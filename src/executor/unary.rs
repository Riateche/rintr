use {
    crate::{
        context::InterpreterContext,
        error::{Error, ErrorId, unsupported},
        executor::{ExpressionOutput, execute_expression},
        pass_control_flow,
        scope::ScopePath,
        value::{DeferredDeref, ValueBox},
    },
    anyhow::Context,
    syn::{ExprUnary, spanned::Spanned},
};

pub fn execute_unary_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprUnary,
) -> anyhow::Result<ExpressionOutput> {
    let source_expr =
        pass_control_flow!(execute_expression(context, scope_path, &expr.expr, None)?);
    if matches!(expr.op, syn::UnOp::Deref(_)) {
        return Ok(ExpressionOutput::Value(ValueBox::new(DeferredDeref::new(
            source_expr,
        ))));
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
        crate::method::MethodKind::Builtin(f) => f(&args).map(ExpressionOutput::Value),
    }
}
