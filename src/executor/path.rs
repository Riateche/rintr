use {
    crate::{
        error::Result, executor::ExecutionContext, name_resolver::resolve_path_as_value,
        scope_path::ScopePath, type_::TypeHint, value::ValueBox,
    },
    syn::ExprPath,
};

pub fn execute_path_expression(
    context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr_path: &ExprPath,
    type_hint: &TypeHint,
) -> Result<ValueBox> {
    resolve_path_as_value(
        context,
        scope_path,
        expr_path.qself.as_ref(),
        &expr_path.path,
        type_hint,
    )
}
