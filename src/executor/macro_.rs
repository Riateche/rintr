use {
    crate::{
        context::InterpreterContext,
        error::unsupported,
        executor::{ExpressionOutput, check_type, execute_expression},
        pass_control_flow,
        scope_path::ScopePath,
        type_::{Type, TypeHint},
        value::ValueBox,
    },
    anyhow::{Context, ensure},
    syn::{Expr, Macro},
};

pub fn execute_macro(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    mac: &Macro,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    if mac.path.is_ident("println") {
        let args = mac.parse_body_with(
            syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated,
        )?;
        if args.len() != 2 {
            return Err(
                unsupported(mac, "only `println!(\"{}\", x)` form is supported for now").into(),
            );
        }
        let format_str = match &args[0] {
            Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(s),
                ..
            }) => s.value(),
            _ => {
                return Err(unsupported(
                    &args[0],
                    "first argument to `println!` must be a string literal",
                )
                .into());
            }
        };
        if format_str != "{}" {
            return Err(
                unsupported(&args[0], "only `\"{}\"` format string is supported for now").into(),
            );
        }
        let value = pass_control_flow!(execute_expression(
            context,
            scope_path,
            &args[1],
            &TypeHint::Infer
        )?);
        let mut output = value.display()?;
        output.push('\n');
        context.print_to_stdout(output)?;
    } else if mac.path.is_ident("assert_eq") {
        let args = mac.parse_body_with(
            syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated,
        )?;
        ensure!(args.len() == 2, "assert_eq! takes 2 arguments");
        let left = pass_control_flow!(execute_expression(
            context,
            scope_path,
            &args[0],
            &TypeHint::Infer
        )?);
        let right = pass_control_flow!(execute_expression(
            context,
            scope_path,
            &args[1],
            &TypeHint::Likely(left.type_().clone())
        )?);
        ensure!(
            left.display()? == right.display()?,
            "assertion failed: `(left == right)`\n  left: `{}`\n right: `{}`",
            left.display()?,
            right.display()?,
        );
    } else if mac.path.is_ident("assert") {
        let args = mac.parse_body_with(
            syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated,
        )?;
        ensure!(args.len() == 1, "assert! takes 1 argument");
        let value = pass_control_flow!(execute_expression(
            context,
            scope_path,
            &args[0],
            &TypeHint::Exact(Type::Bool)
        )?);
        let value = value
            .with(&args[0], |v| v.downcast_ref::<bool>().copied())?
            .context("assert expected bool")?;
        ensure!(value, "assertion failed");
    } else {
        let name = mac
            .path
            .get_ident()
            .map_or_else(|| "?".to_string(), |i| i.to_string());
        return Err(unsupported(&mac.path, &format!("macro `{name}`")).into());
    }
    check_type(ValueBox::new(()), type_hint, mac).map(ExpressionOutput::Value)
}
