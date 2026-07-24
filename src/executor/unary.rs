use {
    crate::{
        CORE_PACKAGE_ID,
        error::{Error, ErrorId, unsupported},
        executor::{
            ExecutionContext, ExpressionOutput, call_function, execute_expression, is_int_literal,
        },
        operators::WELL_KNOWN_TRAITS,
        package_id::LANGUAGE_PRELUDE_PACKAGE_ID,
        pass_control_flow,
        scope_path::ScopePath,
        type_::{NumericType, Type, TypeHint},
        value::{DeferredDeref, ValueBox},
    },
    anyhow::{Context, bail},
    indexmap::IndexMap,
    syn::{ExprUnary, Ident, UnOp, spanned::Spanned},
};

pub fn execute_unary_expression(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr: &ExprUnary,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let mut source_hint = TypeHint::Infer;
    if let Some(Type::Numeric(NumericType::Integer(type_))) = type_hint.as_type()
        && is_int_literal(&expr.expr)
        && matches!(expr.op, UnOp::Neg(_) | UnOp::Not(_))
    {
        source_hint = TypeHint::Likely(Type::Numeric(NumericType::Integer(*type_)));
    }
    let source_expr = pass_control_flow!(execute_expression(
        context.reborrow(),
        scope_path,
        &expr.expr,
        &source_hint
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
            .interpreter
            .scopes
            .trait_impls_for_type(package, source_expr.type_())?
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
    let trait_impl = trait_impl.resolved(context.interpreter)?;
    // Missing method here is an internal error because normally we'll validate the impl
    // before adding it to `package.trait_impls`. It's not implemented right now though.
    let method = trait_impl
        .method(&Ident::new(method_name, expr.span().clone().into_owned()))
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
