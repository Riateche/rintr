use {
    crate::{
        bail1,
        context::InterpreterContext,
        definitions::{TraitInstance, TraitPath},
        error::{Context1, Error, ErrorId, ErrorLevel, Result, unsupported},
        executor::{
            ExecutionContext, ExpressionOutput, bool_value, call_function, execute_expression,
            is_int_literal,
        },
        operators::WELL_KNOWN_TRAITS,
        pass_control_flow,
        scope_path::ScopePath,
        type_::{NumericType, Type, TypeHint},
        value::{RefValue, ValueBox},
    },
    itertools::Itertools,
    proc_macro2::Span,
    syn::{BinOp, ExprBinary, Ident, spanned::Spanned},
};

pub fn execute_binary_expression(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr: &ExprBinary,
    type_hint: &TypeHint,
) -> Result<ExpressionOutput> {
    // Handle && and || separately due to special behavior:
    // * Short circuiting (second part is not always evaluated)
    // * No overloading with traits
    // * Both parts must be boolean
    match expr.op {
        BinOp::And(_) => {
            let left = pass_control_flow!(execute_expression(
                context.reborrow(),
                scope_path,
                &expr.left,
                &TypeHint::Exact(Type::BOOL)
            )?);
            let left = bool_value(&left, &expr.left, context.error_level)?;
            if !left {
                return Ok(ExpressionOutput::Value(ValueBox::new(false)));
            }
            let right = pass_control_flow!(execute_expression(
                context.reborrow(),
                scope_path,
                &expr.right,
                &TypeHint::Exact(Type::BOOL)
            )?);
            let right = bool_value(&right, &expr.right, context.error_level)?;
            return Ok(ExpressionOutput::Value(ValueBox::new(right)));
        }
        BinOp::Or(_) => {
            let left = pass_control_flow!(execute_expression(
                context.reborrow(),
                scope_path,
                &expr.left,
                &TypeHint::Exact(Type::BOOL)
            )?);
            let left = bool_value(&left, &expr.left, context.error_level)?;
            if left {
                return Ok(ExpressionOutput::Value(ValueBox::new(true)));
            }
            let right = pass_control_flow!(execute_expression(
                context.reborrow(),
                scope_path,
                &expr.right,
                &TypeHint::Exact(Type::BOOL)
            )?);
            let right = bool_value(&right, &expr.right, context.error_level)?;
            return Ok(ExpressionOutput::Value(ValueBox::new(right)));
        }
        _ => {}
    }

    let mut left_hint = TypeHint::Infer;
    if let Some(Type::Numeric(NumericType::Integer(type_))) = type_hint.as_type()
        && is_int_literal(&expr.left)
        && is_int_literal(&expr.right)
        && matches!(
            expr.op,
            BinOp::Add(_)
                | BinOp::Sub(_)
                | BinOp::Mul(_)
                | BinOp::Div(_)
                | BinOp::Rem(_)
                | BinOp::BitXor(_)
                | BinOp::BitAnd(_)
                | BinOp::BitOr(_)
                | BinOp::Shl(_)
                | BinOp::Shr(_)
        )
    {
        left_hint = TypeHint::Likely(Type::Numeric(NumericType::Integer(*type_)));
    }

    let left = pass_control_flow!(execute_expression(
        context.reborrow(),
        scope_path,
        &expr.left,
        &left_hint
    )?);
    let (trait_path, method_name, take_ref) = binary_op_to_trait(&expr.op, context.error_level)?;
    let trait_path = trait_path.clone();
    let self_type = left.type_().clone();
    let right_type_hint = right_operand_type_hint(
        context.interpreter,
        &self_type,
        &trait_path,
        take_ref,
        &expr.right,
        &expr.span(),
        context.error_level,
    )?;

    let right = pass_control_flow!(execute_expression(
        context.reborrow(),
        scope_path,
        &expr.right,
        &right_type_hint
    )?);
    let right_type = right.type_().clone();

    let left_arg_value = if take_ref {
        ValueBox::new(RefValue::new(&expr.left, &left)?)
    } else {
        left
    };

    let right_arg_value = if take_ref {
        ValueBox::new(RefValue::new(&expr.right, &right)?)
    } else {
        right
    };

    let trait_instance = TraitInstance {
        trait_: context.interpreter.scopes.trait_item(&trait_path)?.clone(),
        arguments: vec![right_type],
    };
    let trait_impl = context
        .interpreter
        .scopes
        .all_trait_impls(&self_type)
        .find(|impl_| impl_.trait_instance() == &trait_instance);
    let Some(trait_impl) = trait_impl else {
        bail1!(Error::new(
            ErrorId::MissingOperatorTraitImplementation,
            &expr.op,
            format!(
                "trait `{}` is not implemented for {}",
                trait_instance,
                self_type.description_for_error()
            ),
            "unsupported operator",
            context.error_level,
        ));
    };
    // Missing method here is an internal error because normally we'll validate the impl
    // before adding it to `package.trait_impls`. It's not implemented right now though.
    let method = trait_impl
        .resolved(context.interpreter, context.error_level)?
        .method(&Ident::new(method_name, expr.span().clone().into_owned()))
        .with_context1(context.error_level, || {
            format!(
                "missing method {:?} in well known trait {:?}",
                method_name, trait_path.ident
            )
        })?
        .clone();

    tracing::trace!(
        "dispatching binary operator to `impl {} for {}`",
        trait_instance,
        self_type
    );

    let args = vec![
        (expr.left.span(), left_arg_value),
        (expr.right.span(), right_arg_value),
    ];
    call_function(context, method.as_function(), args, &expr.span()).map(ExpressionOutput::Value)
}

fn right_operand_type_hint(
    context: &InterpreterContext,
    left_type: &Type,
    trait_path: &TraitPath,
    _take_ref: bool, // TODO: handle refs
    right_expr: &syn::Expr,
    call_site: &Span,
    error_level: ErrorLevel,
) -> Result<TypeHint> {
    let impls =
        context
            .scopes
            .trait_impls(
                context,
                left_type,
                trait_path.into(),
                call_site,
                None,
                error_level,
            )?
            .into_iter()
            .filter(|impl_| {
                if is_int_literal(right_expr) {
                    impl_.trait_instance().arguments.first().is_some_and(|arg| {
                        arg.as_numeric().is_some_and(|arg| arg.is_known_integer())
                    })
                } else {
                    true
                }
            })
            .collect_vec();
    if impls.len() == 1 {
        let arg_type = impls[0]
            .trait_instance()
            .arguments
            .first()
            .context1(error_level, "missing generic arg in binary operator trait")?;
        Ok(TypeHint::Likely(arg_type.clone()))
    } else {
        Ok(TypeHint::Infer)
    }
}

pub fn binary_op_to_trait(
    op: &syn::BinOp,
    error_level: ErrorLevel,
) -> Result<(&'static TraitPath, &'static str, bool)> {
    let traits = &WELL_KNOWN_TRAITS;
    let (trait_path, method_name, take_ref) = match op {
        BinOp::Add(_) => (&traits.add, "add", false),
        BinOp::Sub(_) => (&traits.sub, "sub", false),
        BinOp::Mul(_) => (&traits.mul, "mul", false),
        BinOp::Div(_) => (&traits.div, "div", false),
        BinOp::Rem(_) => (&traits.rem, "rem", false),
        BinOp::BitXor(_) => (&traits.bit_xor, "bitxor", false),
        BinOp::BitAnd(_) => (&traits.bit_and, "bitand", false),
        BinOp::BitOr(_) => (&traits.bit_or, "bitor", false),
        BinOp::Shl(_) => (&traits.shl, "shl", false),
        BinOp::Shr(_) => (&traits.shr, "shr", false),
        BinOp::Eq(_) => (&traits.partial_eq, "eq", true),
        BinOp::Ne(_) => (&traits.partial_eq, "ne", true),
        BinOp::Lt(_) => (&traits.partial_ord, "lt", true),
        BinOp::Le(_) => (&traits.partial_ord, "le", true),
        BinOp::Ge(_) => (&traits.partial_ord, "ge", true),
        BinOp::Gt(_) => (&traits.partial_ord, "gt", true),
        BinOp::AddAssign(_) => (&traits.add_assign, "add_assign", false),
        BinOp::SubAssign(_) => (&traits.sub_assign, "sub_assign", false),
        BinOp::MulAssign(_) => (&traits.mul_assign, "mul_assign", false),
        BinOp::DivAssign(_) => (&traits.div_assign, "div_assign", false),
        BinOp::RemAssign(_) => (&traits.rem_assign, "rem_assign", false),
        BinOp::BitXorAssign(_) => (&traits.bit_xor_assign, "bitxor_assign", false),
        BinOp::BitAndAssign(_) => (&traits.bit_and_assign, "bitand_assign", false),
        BinOp::BitOrAssign(_) => (&traits.bit_or_assign, "bitor_assign", false),
        BinOp::ShlAssign(_) => (&traits.shl_assign, "shl_assign", false),
        BinOp::ShrAssign(_) => (&traits.shr_assign, "shr_assign", false),
        BinOp::And(_) | BinOp::Or(_) => {
            bail1!(error_level, format!("{op:?} is not a trait-based operator"));
        }
        _ => {
            bail1!(unsupported(&op, "binary operation", error_level));
        }
    };

    Ok((trait_path, method_name, take_ref))
}
