use {
    crate::{
        context::InterpreterContext,
        error::{Error, ErrorId, unsupported},
        executor::{ExpressionOutput, bool_value, call_method, execute_expression},
        pass_control_flow,
        scope::ScopePath,
        type_::Type,
        value::{RefValue, ValueBox},
    },
    anyhow::Context,
    syn::{BinOp, ExprBinary, spanned::Spanned},
};

pub fn execute_binary_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &ExprBinary,
) -> anyhow::Result<ExpressionOutput> {
    // Handle && and || separately due to special behavior:
    // * Short circuiting (second part is not always evaluated)
    // * No overloading with traits
    // * Both parts must be boolean
    match expr.op {
        BinOp::And(_) => {
            let left = pass_control_flow!(execute_expression(
                context,
                scope_path,
                &expr.left,
                Some(&Type::Bool)
            )?);
            let left = bool_value(&left, &expr.left)?;
            if !left {
                return Ok(ExpressionOutput::Value(ValueBox::new(false)));
            }
            let right = pass_control_flow!(execute_expression(
                context,
                scope_path,
                &expr.right,
                Some(&Type::Bool)
            )?);
            let right = bool_value(&right, &expr.right)?;
            return Ok(ExpressionOutput::Value(ValueBox::new(right)));
        }
        BinOp::Or(_) => {
            let left = pass_control_flow!(execute_expression(
                context,
                scope_path,
                &expr.left,
                Some(&Type::Bool)
            )?);
            let left = bool_value(&left, &expr.left)?;
            if left {
                return Ok(ExpressionOutput::Value(ValueBox::new(true)));
            }
            let right = pass_control_flow!(execute_expression(
                context,
                scope_path,
                &expr.right,
                Some(&Type::Bool)
            )?);
            let right = bool_value(&right, &expr.right)?;
            return Ok(ExpressionOutput::Value(ValueBox::new(right)));
        }
        _ => {}
    }

    let left = pass_control_flow!(execute_expression(context, scope_path, &expr.left, None)?);
    let right = pass_control_flow!(execute_expression(context, scope_path, &expr.right, None)?);
    let (trait_path, method_name, take_ref) = match expr.op {
        BinOp::Add(_) => (&context.well_known_traits.add, "add", false),
        BinOp::Sub(_) => (&context.well_known_traits.sub, "sub", false),
        BinOp::Mul(_) => (&context.well_known_traits.mul, "mul", false),
        BinOp::Div(_) => (&context.well_known_traits.div, "div", false),
        BinOp::Rem(_) => (&context.well_known_traits.rem, "rem", false),
        BinOp::BitXor(_) => (&context.well_known_traits.bit_xor, "bitxor", false),
        BinOp::BitAnd(_) => (&context.well_known_traits.bit_and, "bitand", false),
        BinOp::BitOr(_) => (&context.well_known_traits.bit_or, "bitor", false),
        BinOp::Shl(_) => (&context.well_known_traits.shl, "shl", false),
        BinOp::Shr(_) => (&context.well_known_traits.shr, "shr", false),
        BinOp::Eq(_) => (&context.well_known_traits.partial_eq, "eq", true),
        BinOp::Ne(_) => (&context.well_known_traits.partial_eq, "ne", true),
        BinOp::Lt(_) => (&context.well_known_traits.partial_ord, "lt", true),
        BinOp::Le(_) => (&context.well_known_traits.partial_ord, "le", true),
        BinOp::Ge(_) => (&context.well_known_traits.partial_ord, "ge", true),
        BinOp::Gt(_) => (&context.well_known_traits.partial_ord, "gt", true),
        BinOp::AddAssign(_) => (&context.well_known_traits.add_assign, "add_assign", false),
        BinOp::SubAssign(_) => (&context.well_known_traits.sub_assign, "sub_assign", false),
        BinOp::MulAssign(_) => (&context.well_known_traits.mul_assign, "mul_assign", false),
        BinOp::DivAssign(_) => (&context.well_known_traits.div_assign, "div_assign", false),
        BinOp::RemAssign(_) => (&context.well_known_traits.rem_assign, "rem_assign", false),
        BinOp::BitXorAssign(_) => (
            &context.well_known_traits.bit_xor_assign,
            "bitxor_assign",
            false,
        ),
        BinOp::BitAndAssign(_) => (
            &context.well_known_traits.bit_and_assign,
            "bitand_assign",
            false,
        ),
        BinOp::BitOrAssign(_) => (
            &context.well_known_traits.bit_or_assign,
            "bitor_assign",
            false,
        ),
        BinOp::ShlAssign(_) => (&context.well_known_traits.shl_assign, "shl_assign", false),
        BinOp::ShrAssign(_) => (&context.well_known_traits.shr_assign, "shr_assign", false),
        BinOp::And(_) | BinOp::Or(_) => {
            unreachable!("handled above")
        }
        _ => {
            return Err(unsupported(&expr.op, "binary operation").into());
        }
    };
    let trait_path = trait_path.clone();

    let self_type = left.type_().clone();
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

    let package = context
        .packages
        .get(scope_path.package_id())
        .with_context(|| format!("unknown package {:?}", scope_path.package_id()))?;
    let trait_impl = package
        .trait_impls
        .get(&self_type)
        .into_iter()
        .flatten()
        .find(|impl_| {
            // TODO: also check that the trait's generic parameter in the impl
            // matches `right.type_()`. For now, as a substitute for generic paramter check,
            // we check the method's argument type.
            impl_.trait_.parent_scope_path == trait_path.parent_scope_path
                && impl_.trait_.syn_item.ident == trait_path.ident
                && impl_.methods.iter().any(|m| {
                    m.name == method_name
                        && m.arguments
                            .get(1)
                            .is_some_and(|arg| arg == right_arg_value.type_())
                })
        });
    let Some(trait_impl) = trait_impl else {
        return Err(Error::single(
            ErrorId::MissingOperatorTraitImplementation,
            &expr.op,
            format!(
                "trait `{}` is not implemented for `{}`",
                trait_path.ident, self_type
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
        })?
        .clone();

    let args = vec![
        (expr.left.span(), left_arg_value),
        (expr.right.span(), right_arg_value),
    ];
    call_method(context, expr, &method, args).map(ExpressionOutput::Value)
}
