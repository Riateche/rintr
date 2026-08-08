use {
    crate::{
        bail1, ensure1,
        error::{Context1, Error, ErrorId, Result, unsupported},
        executor::{ExecutionContext, ExpressionOutput, check_type, execute_expression},
        pass_control_flow,
        scope_path::ScopePath,
        type_::{Type, TypeHint},
        value::ValueBox,
    },
    syn::{Expr, Macro},
};

pub fn execute_macro(
    mut context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    mac: &Macro,
    type_hint: &TypeHint,
) -> Result<ExpressionOutput> {
    if mac.path.is_ident("println") {
        let args = mac
            .parse_body_with(syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated)
            .map_err(|e| {
                Error::new(
                    ErrorId::SyntaxError,
                    &e.span(),
                    e.to_string(),
                    "invalid syntax",
                    context.error_level,
                )
            })?;
        if args.len() != 2 {
            bail1!(unsupported(
                mac,
                "only `println!(\"{}\", x)` form is supported for now",
                context.error_level
            ));
        }
        let format_str = match &args[0] {
            Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(s),
                ..
            }) => s.value(),
            _ => {
                bail1!(unsupported(
                    &args[0],
                    "first argument to `println!` must be a string literal",
                    context.error_level,
                ));
            }
        };
        if format_str != "{}" {
            bail1!(unsupported(
                &args[0],
                "only `\"{}\"` format string is supported for now",
                context.error_level
            ));
        }
        let value = pass_control_flow!(execute_expression(
            context.reborrow(),
            scope_path,
            &args[1],
            &TypeHint::Infer
        )?);
        let mut output = value.display().map_err(|e| e.with_span(mac))?;
        output.push('\n');
        context.interpreter.print_to_stdout(output)?;
    } else if mac.path.is_ident("assert_eq") {
        let args = mac
            .parse_body_with(syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated)
            .map_err(|e| {
                Error::new(
                    ErrorId::SyntaxError,
                    &e.span(),
                    e.to_string(),
                    "invalid syntax",
                    context.error_level,
                )
            })?;
        ensure1!(
            args.len() == 2,
            context.error_level,
            "assert_eq! takes 2 arguments"
        );
        let left = pass_control_flow!(execute_expression(
            context.reborrow(),
            scope_path,
            &args[0],
            &TypeHint::Infer
        )?);
        let right = pass_control_flow!(execute_expression(
            context.reborrow(),
            scope_path,
            &args[1],
            &TypeHint::Likely(left.type_().clone())
        )?);
        ensure1!(
            left.display().map_err(|e| e.with_span(mac))?
                == right.display().map_err(|e| e.with_span(mac))?,
            context.error_level,
            format!(
                "assertion failed: `(left == right)`\n  left: `{}`\n right: `{}`",
                left.display().map_err(|e| e.with_span(mac))?,
                right.display().map_err(|e| e.with_span(mac))?
            )
        );
    } else if mac.path.is_ident("assert") {
        let args = mac
            .parse_body_with(syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated)
            .map_err(|e| {
                Error::new(
                    ErrorId::SyntaxError,
                    &e.span(),
                    e.to_string(),
                    "invalid syntax",
                    context.error_level,
                )
            })?;
        ensure1!(
            args.len() == 1,
            context.error_level,
            "assert! takes 1 argument"
        );
        let value = pass_control_flow!(execute_expression(
            context.reborrow(),
            scope_path,
            &args[0],
            &TypeHint::Exact(Type::BOOL)
        )?);
        let value = value
            .with(&args[0], |v| v.downcast_ref::<bool>().copied())?
            .context1(context.error_level, "assert expected bool")?;
        ensure1!(value, context.error_level, "assertion failed");
    } else {
        let name = mac
            .path
            .get_ident()
            .map_or_else(|| "?".to_string(), |i| i.to_string());
        bail1!(unsupported(
            &mac.path,
            format!("macro `{name}`"),
            context.error_level
        ));
    }
    check_type(ValueBox::unit(), type_hint, mac, context.error_level).map(ExpressionOutput::Value)
}
