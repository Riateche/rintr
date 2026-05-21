use {
    crate::{
        context::{Binding, EnumDef, FunctionContext, InterpreterContext, ScopeContext},
        error::ErrorKind,
        source::{Source, SourceId},
        value::{BoolValue, EnumValue, U32Value, UnitValue, Value},
    },
    anyhow::{bail, ensure},
    std::io::{Write, stdout},
    syn::{BinOp, Block, Expr, ItemFn, Macro, spanned::Spanned},
};

// TODO: pass function arguments; output return value
pub fn execute_function(
    interpreter: &mut InterpreterContext,
    source_id: SourceId,
    function: &ItemFn,
) -> anyhow::Result<()> {
    // TODO: add arguments to context
    let mut context = FunctionContext {
        source_id,
        interpreter,
        arguments: Vec::new(),
        scopes: Vec::new(),
    };
    execute_block(&mut context, &function.block)?;
    Ok(())
}

fn execute_block_in_scope(context: &mut FunctionContext<'_>, block: &Block) -> anyhow::Result<()> {
    let source = context.source().clone();
    for stmt in &block.stmts {
        match stmt {
            syn::Stmt::Local(local) => match &local.pat {
                syn::Pat::Ident(pat_ident) => {
                    let init = local.init.as_ref().ok_or_else(|| {
                        ErrorKind::Unsupported("non-initialized binding".into())
                            .with_span(source.clone(), local.span())
                    })?;
                    let value = execute_expression(context, &init.expr)?;
                    context
                        .scopes
                        .last_mut()
                        .expect("missing current block scope")
                        .bindings
                        .push(Binding {
                            ident: pat_ident.ident.clone(),
                            value,
                        });
                }
                _ => todo!(),
            },
            syn::Stmt::Item(item) => match item {
                syn::Item::Enum(item_enum) => {
                    let type_name = item_enum.ident.to_string();
                    let variants = item_enum
                        .variants
                        .iter()
                        .map(|v| {
                            if !matches!(v.fields, syn::Fields::Unit) {
                                return Err(ErrorKind::Unsupported(
                                    "enum variants with fields".into(),
                                )
                                .with_span(source.clone(), v.span())
                                .into());
                            }
                            Ok(v.ident.to_string())
                        })
                        .collect::<anyhow::Result<Vec<_>>>()?;
                    context
                        .interpreter
                        .type_defs
                        .insert(type_name, EnumDef { variants });
                }
                _ => todo!(),
            },
            syn::Stmt::Expr(expr, _semi) => {
                execute_expression(context, expr)?;
            }
            syn::Stmt::Macro(stmt_macro) => {
                execute_macro(context, &stmt_macro.mac, &source)?;
            }
        }
    }
    Ok(())
}

fn execute_macro(
    context: &mut FunctionContext<'_>,
    mac: &Macro,
    source: &Source,
) -> anyhow::Result<()> {
    if mac.path.is_ident("println") {
        let args = mac.parse_body_with(
            syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated,
        )?;
        if args.len() != 2 {
            return Err(ErrorKind::Unsupported(
                "only `println!(\"{{}}\", x)` form is supported for now".into(),
            )
            .with_span(source.clone(), mac.span())
            .into());
        }
        let format_str = match &args[0] {
            Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(s),
                ..
            }) => s.value(),
            _ => {
                return Err(ErrorKind::Unsupported(
                    "first argument to `println!` must be a string literal".into(),
                )
                .with_span(source.clone(), args[0].span())
                .into());
            }
        };
        if format_str != "{}" {
            return Err(ErrorKind::Unsupported(
                "only `\"{}\"` format string is supported for now".into(),
            )
            .with_span(source.clone(), args[0].span())
            .into());
        }
        let value = execute_expression(context, &args[1])?;
        let mut output = value.display();
        output.push('\n');
        if context.interpreter.capture_stdout {
            context
                .interpreter
                .stdout
                .extend_from_slice(output.as_bytes());
        } else {
            stdout().write_all(output.as_bytes())?;
            stdout().flush()?;
        }
    } else if mac.path.is_ident("assert_eq") {
        let args = mac.parse_body_with(
            syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated,
        )?;
        ensure!(args.len() == 2, "assert_eq! takes 2 arguments");
        let left = execute_expression(context, &args[0])?;
        let right = execute_expression(context, &args[1])?;
        ensure!(
            left.display() == right.display(),
            "assertion failed: `(left == right)`\n  left: `{}`\n right: `{}`",
            left.display(),
            right.display()
        );
    } else {
        return Err(ErrorKind::Unsupported(format!(
            "macro `{}`",
            mac.path
                .get_ident()
                .map_or_else(|| "?".to_string(), |i| i.to_string())
        ))
        .with_span(source.clone(), mac.path.span())
        .into());
    }
    Ok(())
}

// TODO: context, return value
fn execute_block(context: &mut FunctionContext<'_>, block: &Block) -> anyhow::Result<()> {
    context.scopes.push(ScopeContext {
        bindings: Vec::new(),
    });

    let result = execute_block_in_scope(context, block);

    context
        .scopes
        .pop()
        .expect("missing block scope at exit from block");

    result
}

fn execute_expression(
    context: &mut FunctionContext<'_>,
    expr: &Expr,
) -> anyhow::Result<Box<dyn Value>> {
    let source = context.source().clone();
    match expr {
        Expr::Array(_expr_array) => todo!(),
        Expr::Assign(_expr_assign) => todo!(),
        Expr::Async(_expr_async) => todo!(),
        Expr::Await(_expr_await) => todo!(),
        Expr::Binary(expr) => {
            let left = execute_expression(context, &expr.left)?;
            let right = execute_expression(context, &expr.right)?;
            let result = match expr.op {
                BinOp::Add(_) => left.add(right.as_ref()),
                BinOp::BitOr(_) => left.bit_or(right.as_ref()),
                BinOp::BitAnd(_) => left.bit_and(right.as_ref()),
                BinOp::BitXor(_) => left.bit_xor(right.as_ref()),
                _ => {
                    return Err(ErrorKind::Unsupported("binary operation".into())
                        .with_span(source.clone(), expr.op.span())
                        .into());
                }
            };
            result.map_err(|e| {
                ErrorKind::Other(e.to_string())
                    .with_span(source, expr.span())
                    .into()
            })
        }
        Expr::Block(_expr_block) => todo!(),
        Expr::Break(_expr_break) => todo!(),
        Expr::Call(expr_call) => {
            let func_name = match expr_call.func.as_ref() {
                Expr::Path(path)
                    if path.qself.is_none()
                        && path.path.leading_colon.is_none()
                        && path.path.segments.len() == 1 =>
                {
                    path.path.segments[0].ident.to_string()
                }
                _ => bail!("only simple function calls are supported"),
            };
            bail!("unknown function: {}", func_name.as_str());
        }
        Expr::Cast(_expr_cast) => todo!(),
        Expr::Closure(_expr_closure) => todo!(),
        Expr::Const(_expr_const) => todo!(),
        Expr::Continue(_expr_continue) => todo!(),
        Expr::Field(_expr_field) => todo!(),
        Expr::ForLoop(_expr_for_loop) => todo!(),
        Expr::Group(_expr_group) => todo!(),
        Expr::If(_expr_if) => todo!(),
        Expr::Index(_expr_index) => todo!(),
        Expr::Infer(_expr_infer) => todo!(),
        Expr::Let(_expr_let) => todo!(),
        Expr::Lit(expr_lit) => match &expr_lit.lit {
            syn::Lit::Str(_lit_str) => todo!(),
            syn::Lit::ByteStr(_lit_byte_str) => todo!(),
            syn::Lit::CStr(_lit_cstr) => todo!(),
            syn::Lit::Byte(_lit_byte) => todo!(),
            syn::Lit::Char(_lit_char) => todo!(),
            syn::Lit::Int(lit_int) => match lit_int.suffix() {
                "u32" => {
                    let v: u32 = lit_int.base10_parse().map_err(|e| {
                        ErrorKind::Other(e.to_string()).with_span(source.clone(), lit_int.span())
                    })?;
                    Ok(Box::new(U32Value(v)))
                }
                unknown => Err(
                    ErrorKind::Unsupported(format!("literal suffix `{unknown}`"))
                        .with_span(source, lit_int.span())
                        .into(),
                ),
            },
            syn::Lit::Float(_lit_float) => todo!(),
            syn::Lit::Bool(lit_bool) => Ok(Box::new(BoolValue(lit_bool.value))),
            syn::Lit::Verbatim(_literal) => todo!(),
            _ => todo!(),
        },
        Expr::Loop(_expr_loop) => todo!(),
        Expr::Macro(expr_macro) => {
            execute_macro(context, &expr_macro.mac, &source)?;
            Ok(Box::new(UnitValue))
        }
        Expr::Match(_expr_match) => todo!(),
        Expr::MethodCall(call) => Err(ErrorKind::Unsupported("method call".into())
            .with_span(source, call.span())
            .into()),
        Expr::Paren(_expr_paren) => todo!(),
        Expr::Path(expr_path) => {
            if expr_path.qself.is_some() {
                return Err(ErrorKind::Unsupported("qualified paths".into())
                    .with_span(source, expr_path.span())
                    .into());
            }
            if expr_path.path.leading_colon.is_some() {
                return Err(ErrorKind::Unsupported("absolute paths".into())
                    .with_span(source, expr_path.path.span())
                    .into());
            }
            let segments = &expr_path.path.segments;
            if segments.len() == 2
                && matches!(segments[0].arguments, syn::PathArguments::None)
                && matches!(segments[1].arguments, syn::PathArguments::None)
            {
                let type_name = segments[0].ident.to_string();
                let variant_name = segments[1].ident.to_string();
                if let Some(enum_def) = context.interpreter.type_defs.get(&type_name) {
                    if enum_def.variants.contains(&variant_name) {
                        return Ok(Box::new(EnumValue {
                            type_name,
                            variant: variant_name,
                        }));
                    }
                    return Err(ErrorKind::UnresolvedName(format!(
                        "`{type_name}::{variant_name}`"
                    ))
                    .with_span(source, segments[1].ident.span())
                    .into());
                }
            }
            if segments.len() != 1 {
                return Err(ErrorKind::Unsupported("multi-segment paths".into())
                    .with_span(source, expr_path.path.span())
                    .into());
            }
            let segment = &segments[0];
            if !matches!(segment.arguments, syn::PathArguments::None) {
                return Err(ErrorKind::Unsupported("path arguments".into())
                    .with_span(source, segment.arguments.span())
                    .into());
            }
            let ident = &segment.ident;

            let binding = context
                .scopes
                .iter()
                .rev()
                .flat_map(|scope| scope.bindings.iter().rev())
                .chain(context.arguments.iter().rev())
                .find(|b| &b.ident == ident)
                .ok_or_else(|| {
                    ErrorKind::UnresolvedName(ident.to_string()).with_span(source, ident.span())
                })?;

            Ok(binding.value.clone_box())
        }
        Expr::Range(_expr_range) => todo!(),
        Expr::RawAddr(_expr_raw_addr) => todo!(),
        Expr::Reference(_expr_reference) => todo!(),
        Expr::Repeat(_expr_repeat) => todo!(),
        Expr::Return(_expr_return) => todo!(),
        Expr::Struct(_expr_struct) => todo!(),
        Expr::Try(_expr_try) => todo!(),
        Expr::TryBlock(_expr_try_block) => todo!(),
        Expr::Tuple(_expr_tuple) => todo!(),
        Expr::Unary(_expr_unary) => todo!(),
        Expr::Unsafe(_expr_unsafe) => todo!(),
        Expr::Verbatim(_token_stream) => todo!(),
        Expr::While(_expr_while) => todo!(),
        Expr::Yield(_expr_yield) => todo!(),
        _ => todo!(),
    }
}

pub fn register_items(
    interpreter: &mut InterpreterContext,
    source_id: SourceId,
    items: &[syn::Item],
) -> anyhow::Result<()> {
    let source = interpreter
        .source_storage
        .get(source_id)
        .expect("invalid source id in context")
        .clone();
    for item in items {
        match item {
            syn::Item::Enum(item_enum) => {
                let type_name = item_enum.ident.to_string();
                let variants = item_enum
                    .variants
                    .iter()
                    .map(|v| {
                        if !matches!(v.fields, syn::Fields::Unit) {
                            return Err(ErrorKind::Unsupported("enum variants with fields".into())
                                .with_span(source.clone(), v.span())
                                .into());
                        }
                        Ok(v.ident.to_string())
                    })
                    .collect::<anyhow::Result<Vec<_>>>()?;
                interpreter
                    .type_defs
                    .insert(type_name, EnumDef { variants });
            }
            syn::Item::Fn(_) => {}
            _ => todo!(),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Interpreter;
    use anyhow::{Context, ensure};
    use proc_macro2::TokenStream;
    use std::str::FromStr;

    #[test]
    fn check_scope_balance() -> anyhow::Result<()> {
        let mut interpreter = Interpreter::new();

        let source = r#"
fn main() {
    let a = 1_u32;
    let b = 2_u32;
    println!("{}", a + b);
}"#;
        let source_id = interpreter.add_source(None, source.to_string())?;

        let tokens =
            TokenStream::from_str(source).map_err(|e| anyhow::anyhow!("lex error: {e}"))?;
        let ast: syn::File =
            syn::parse2(tokens).map_err(|e| anyhow::anyhow!("parse error: {e}"))?;

        let main_fn = ast
            .items
            .iter()
            .find_map(|item| match item {
                syn::Item::Fn(f) if f.sig.ident == "main" => Some(f),
                _ => None,
            })
            .context("no `main` function found")?;

        let mut function_context = FunctionContext {
            source_id,
            interpreter: &mut interpreter.context,
            arguments: Vec::new(),
            scopes: Vec::new(),
        };
        execute_block(&mut function_context, &main_fn.block)?;

        ensure!(
            function_context.scopes.is_empty(),
            "scopes are not empty after block execution"
        );

        Ok(())
    }
}
