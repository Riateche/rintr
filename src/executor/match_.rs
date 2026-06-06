use {
    crate::{
        context::InterpreterContext,
        error::unsupported,
        executor::execute_expression,
        scope::ScopePath,
        value::{EnumValue, ValueBox},
    },
    syn::ExprMatch,
};

pub fn execute_match_expression(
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
