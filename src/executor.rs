use {
    crate::{
        context::{Binding, FunctionContext, InterpreterContext, ScopeContext, SourceId},
        error::ErrorKind,
        value::{BoolValue, U32Value, Value},
    },
    anyhow::{Context, bail, ensure},
    std::io::{Write, stdout},
    syn::{BinOp, Block, Expr, ItemFn, spanned::Spanned},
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
    // TODO: avoid expensive copy
    let source = context.source()?.clone();
    for stmt in &block.stmts {
        match stmt {
            syn::Stmt::Local(local) => match &local.pat {
                syn::Pat::Ident(pat_ident) => {
                    let init = local
                        .init
                        .as_ref()
                        .context("non-initialized binding is not supported yet")?;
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
            syn::Stmt::Item(_item) => todo!(),
            syn::Stmt::Expr(_expr, _semi) => todo!(),
            syn::Stmt::Macro(stmt_macro) => {
                let mac = &stmt_macro.mac;
                ensure!(
                    mac.path.is_ident("println"),
                    "only `println!` macro is supported for now"
                );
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
                    _ => bail!("first argument to `println!` must be a string literal"),
                };
                ensure!(
                    format_str == "{}",
                    "only `\"{{}}\"` format string is supported for now"
                );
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
            }
        }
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
    match expr {
        Expr::Array(_expr_array) => todo!(),
        Expr::Assign(_expr_assign) => todo!(),
        Expr::Async(_expr_async) => todo!(),
        Expr::Await(_expr_await) => todo!(),
        Expr::Binary(expr) => {
            let left = execute_expression(context, &expr.left)?;
            let right = execute_expression(context, &expr.right)?;
            match expr.op {
                BinOp::Add(_) => left.add(right.as_ref()),
                BinOp::BitOr(_) => left.bit_or(right.as_ref()),
                BinOp::BitAnd(_) => left.bit_and(right.as_ref()),
                BinOp::BitXor(_) => left.bit_xor(right.as_ref()),
                _ => bail!("unsupported binary operation"),
            }
        }
        Expr::Block(_expr_block) => todo!(),
        Expr::Break(_expr_break) => todo!(),
        Expr::Call(_expr_call) => todo!(),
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
                "u32" => Ok(Box::new(U32Value(lit_int.base10_parse()?))),
                unknown => bail!("unsupported literal suffix: {unknown:?}"),
            },
            syn::Lit::Float(_lit_float) => todo!(),
            syn::Lit::Bool(lit_bool) => Ok(Box::new(BoolValue(lit_bool.value))),
            syn::Lit::Verbatim(_literal) => todo!(),
            _ => todo!(),
        },
        Expr::Loop(_expr_loop) => todo!(),
        Expr::Macro(_expr_macro) => todo!(),
        Expr::Match(_expr_match) => todo!(),
        Expr::MethodCall(_expr_method_call) => todo!(),
        Expr::Paren(_expr_paren) => todo!(),
        Expr::Path(expr_path) => {
            ensure!(
                expr_path.qself.is_none(),
                "qualified paths are not supported yet"
            );
            ensure!(
                expr_path.path.leading_colon.is_none(),
                "absolute paths are not supported yet"
            );
            ensure!(
                expr_path.path.segments.len() == 1,
                "multi-segment paths are not supported yet"
            );
            let segment = &expr_path.path.segments[0];
            ensure!(
                matches!(segment.arguments, syn::PathArguments::None),
                "path arguments are not supported yet"
            );
            let ident = &segment.ident;

            let binding = context
                .scopes
                .iter()
                .rev()
                .flat_map(|scope| scope.bindings.iter().rev())
                .chain(context.arguments.iter().rev())
                .find(|b| &b.ident == ident)
                .with_context(|| format!("cannot find `{ident}` in scope"))?;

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Interpreter;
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
