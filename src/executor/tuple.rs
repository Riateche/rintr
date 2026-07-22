use crate::{
    ScopePath,
    context::InterpreterContext,
    executor::{ExpressionOutput, execute_expression},
    pass_control_flow,
    type_::TypeHint,
    value::{TupleValue, ValueBox},
};

pub fn execute_tuple_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &syn::ExprTuple,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    if expr.elems.is_empty() {
        return Ok(ExpressionOutput::Value(ValueBox::new(())));
    }
    let mut fields = Vec::new();
    for (index, elem) in expr.elems.iter().enumerate() {
        let elem_type_hint = type_hint.map_type(|t| {
            t.as_tuple()
                .filter(|t| t.fields().len() == expr.elems.len())
                .and_then(|t| t.fields().get(index))
                .cloned()
        });
        let value = pass_control_flow!(execute_expression(
            context,
            scope_path,
            elem,
            &elem_type_hint,
        )?);
        fields.push(value);
    }
    let value = TupleValue::new(fields);
    Ok(ExpressionOutput::Value(ValueBox::new(value)))
}
