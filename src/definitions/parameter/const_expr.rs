//! Running an expression written in type position.
//!
//! An array length and a const generic argument are anonymous consts, so anything a `const`
//! item's initializer may be, one of these may be too. The literal and bare-parameter cases
//! are answered without running anything -- see [`evaluate_const_param_expr`] -- and
//! everything else lands here, which analyzes the body scope initialization built for it,
//! lowers it and executes it.
//!
//! Rust forbids a generic parameter in an anonymous const operation, so there is nothing to
//! defer: the value is produced where the expression is written, not where the item is used.
//!
//! [`evaluate_const_param_expr`]: super::evaluate_const_param_expr

use {
    crate::{
        Error, ErrorId, ErrorLevel, Result, ScopePath, bail,
        definitions::{ConstDefinition, ConstParameterValue, Knowns},
        ensure,
        error::{Context, WithErrSpan},
        execution::{MemoryRef, evaluate_const_with_tmp_stack, execute_const_body},
        instantiations::ConstArgument,
        packages::Definitions,
        type_::{IntegerValue, Type},
        type_check::{ConstAnalysisInput, ConstBody, SynConst},
    },
    quote::ToTokens,
    std::sync::Arc,
    syn::spanned::Spanned,
};

/// Evaluate a const argument that is neither a literal nor a bare const parameter.
pub(super) fn evaluate_non_trivial_const_param_expr(
    context: Definitions<'_>,
    parent_scope_path: &ScopePath,
    expr: &syn::Expr,
    type_: &Type,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<ConstParameterValue> {
    ensure_allowed_const_param_type(type_, expr, error_level)?;
    let key = ConstArgument {
        scope_path: parent_scope_path.clone(),
        expr: Arc::new(expr.clone()),
        type_: type_.clone(),
    };
    context.instantiations.const_arg_values.get_or_compute(
        &key,
        || {
            Error::new(
                ErrorId::CyclicDefinition,
                expr,
                format!(
                    "cannot evaluate `{}` because it depends on itself",
                    expr.to_token_stream()
                ),
                "cyclic definition",
                error_level,
            )
        },
        || {
            let body = context
                .const_arg_body(parent_scope_path, &key.expr)?
                .with_context(ErrorLevel::Detailed, || {
                    format!(
                        "no body was built for the const argument `{}` in {}",
                        expr.to_token_stream(),
                        parent_scope_path
                    )
                })
                .or_err_span(expr)?;
            let body = ConstBody::parse(
                context,
                &ConstAnalysisInput::new(
                    SynConst::Anonymous(Arc::clone(&key.expr)),
                    Arc::clone(body),
                    // No parameters to instantiate: a const operation that names one is
                    // rejected below rather than deferred to a use site.
                    None,
                    knowns.clone(),
                    type_.clone(),
                    parent_scope_path.clone(),
                ),
            )?;
            body.ensure_no_generic_params(error_level)?;
            let body = body.lower(context)?;
            let layout = type_.memory_layout(context).or_err_span(expr)?;
            let size = layout
                .size
                .context(ErrorLevel::Detailed, "a const argument cannot be unsized")
                .or_err_span(expr)?;
            let output_memory = context.memory.allocate_buffer(size, layout.alignment)?;
            let value = execute_const_body(context, &body, &output_memory.as_ref(), error_level)
                .or_err_span(expr)?;
            // Read before `output_memory` goes out of scope and frees itself: unlike a const
            // item's value, nothing keeps a reference into this one -- it is a scalar, and it
            // is copied out here.
            load_const_param_value(type_, &value)
        },
    )
}

/// The value of a `const` item or associated const named in const argument position.
///
/// It needs no memo of its own: `evaluate_const_standalone` goes through `const_values`,
/// which is keyed by the definition, so the same const named from two places is evaluated
/// once.
pub(super) fn evaluate_const_item_as_const_param(
    context: Definitions<'_>,
    definition: &ConstDefinition,
    path: &syn::ExprPath,
    type_: &Type,
    error_level: ErrorLevel,
) -> Result<ConstParameterValue> {
    ensure_allowed_const_param_type(type_, path, error_level)?;
    // A const's declared type is already resolved, so this says what is wrong directly
    // rather than letting the mismatch surface from inside an analysed body.
    ensure!(
        definition.type_() == type_,
        Error::new(
            ErrorId::TypeMismatch,
            path,
            format!(
                "expected type `{}`, provided `{}`",
                type_,
                definition.type_()
            ),
            "type mismatch",
            error_level,
        )
    );
    let value = evaluate_const_with_tmp_stack(context, definition, &path.span(), error_level)?;
    load_const_param_value(type_, &value.buffer().as_ref())
}

/// Reject a type that could never be a const parameter's.
///
/// Defensive: every caller of [`evaluate_const_param_expr`](super::evaluate_const_param_expr)
/// passes a concrete primitive -- `usize` for an array length, the declared type for a const
/// argument -- so this only catches a type that got there by mistake.
fn ensure_allowed_const_param_type(
    type_: &Type,
    expr: &impl Spanned,
    error_level: ErrorLevel,
) -> Result<()> {
    let is_evaluable = type_
        .as_numeric()
        .is_some_and(|type_| type_.as_integer().is_some())
        || type_ == &Type::BOOL
        || type_ == &Type::CHAR;
    ensure!(
        is_evaluable,
        Error::new(
            ErrorId::InvalidConstParameterValue,
            expr,
            "invalid const parameter value",
            "not allowed",
            error_level,
        )
    );
    Ok(())
}

/// Read a const parameter's value out of the memory its evaluation wrote.
///
/// The type has already been through [`ensure_evaluable_type`], so the final arm is only
/// reachable if the two disagree.
fn load_const_param_value(type_: &Type, memory: &MemoryRef) -> Result<ConstParameterValue> {
    if let Some(type_) = type_.as_numeric().and_then(|type_| type_.as_integer()) {
        return Ok(IntegerValue::load(*type_, memory)?.into());
    }
    if type_ == &Type::BOOL {
        return Ok(memory.load_value::<bool>()?.into());
    }
    if type_ == &Type::CHAR {
        return Ok(memory.load_value::<char>()?.into());
    }
    bail!(
        ErrorLevel::Detailed,
        "const parameter type `{type_}` is not a value this can read"
    )
}
