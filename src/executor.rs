use {
    crate::{
        context::{Binding, FunctionContext, InterpreterContext, ScopeContext},
        value::{U32Value, Value},
    },
    anyhow::{Context, bail, ensure},
    scopeguard::defer,
    std::io::{Write, stdout},
    syn::{BinOp, Block, Expr, ItemFn},
};

// TODO: pass function arguments; output return value
pub fn execute_function(
    interpreter: &mut InterpreterContext,
    function: &ItemFn,
) -> anyhow::Result<()> {
    // TODO: add arguments to context
    let mut context = FunctionContext {
        interpreter,
        arguments: Vec::new(),
        scopes: Vec::new(),
    };
    execute_block(&mut context, &function.block)?;
    Ok(())
}

// TODO: context, return value
fn execute_block(context: &mut FunctionContext<'_>, block: &Block) -> anyhow::Result<()> {
    context.scopes.push(ScopeContext {
        bindings: Vec::new(),
    });
    // TODO: fix
    //defer! { context.scopes.pop().expect("missing block scope at exit from block"); }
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
            syn::Stmt::Item(item) => todo!(),
            syn::Stmt::Expr(expr, semi) => todo!(),
            syn::Stmt::Macro(stmt_macro) => {
                let mac = &stmt_macro.mac;
                ensure!(
                    mac.path.is_ident("println"),
                    "only `println!` macro is supported for now"
                );
                let args = mac.parse_body_with(
                    syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated,
                )?;
                ensure!(
                    args.len() == 2,
                    "only `println!(\"{{}}\", x)` form is supported for now"
                );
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

fn execute_expression(
    context: &mut FunctionContext<'_>,
    expr: &Expr,
) -> anyhow::Result<Box<dyn Value>> {
    match expr {
        Expr::Array(expr_array) => todo!(),
        Expr::Assign(expr_assign) => todo!(),
        Expr::Async(expr_async) => todo!(),
        Expr::Await(expr_await) => todo!(),
        Expr::Binary(expr) => {
            ensure!(
                matches!(expr.op, BinOp::Add(_)),
                "only + is supported for now"
            );
            let left = execute_expression(context, &expr.left)?;
            let right = execute_expression(context, &expr.right)?;
            left.add(right.as_ref())
        }
        Expr::Block(expr_block) => todo!(),
        Expr::Break(expr_break) => todo!(),
        Expr::Call(expr_call) => todo!(),
        Expr::Cast(expr_cast) => todo!(),
        Expr::Closure(expr_closure) => todo!(),
        Expr::Const(expr_const) => todo!(),
        Expr::Continue(expr_continue) => todo!(),
        Expr::Field(expr_field) => todo!(),
        Expr::ForLoop(expr_for_loop) => todo!(),
        Expr::Group(expr_group) => todo!(),
        Expr::If(expr_if) => todo!(),
        Expr::Index(expr_index) => todo!(),
        Expr::Infer(expr_infer) => todo!(),
        Expr::Let(expr_let) => todo!(),
        Expr::Lit(expr_lit) => match &expr_lit.lit {
            syn::Lit::Str(lit_str) => todo!(),
            syn::Lit::ByteStr(lit_byte_str) => todo!(),
            syn::Lit::CStr(lit_cstr) => todo!(),
            syn::Lit::Byte(lit_byte) => todo!(),
            syn::Lit::Char(lit_char) => todo!(),
            syn::Lit::Int(lit_int) => match lit_int.suffix() {
                "u32" => Ok(Box::new(U32Value(lit_int.base10_parse()?))),
                unknown => bail!("unsupported literal suffix: {unknown:?}"),
            },
            syn::Lit::Float(lit_float) => todo!(),
            syn::Lit::Bool(lit_bool) => todo!(),
            syn::Lit::Verbatim(literal) => todo!(),
            _ => todo!(),
        },
        Expr::Loop(expr_loop) => todo!(),
        Expr::Macro(expr_macro) => todo!(),
        Expr::Match(expr_match) => todo!(),
        Expr::MethodCall(expr_method_call) => todo!(),
        Expr::Paren(expr_paren) => todo!(),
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
        Expr::Range(expr_range) => todo!(),
        Expr::RawAddr(expr_raw_addr) => todo!(),
        Expr::Reference(expr_reference) => todo!(),
        Expr::Repeat(expr_repeat) => todo!(),
        Expr::Return(expr_return) => todo!(),
        Expr::Struct(expr_struct) => todo!(),
        Expr::Try(expr_try) => todo!(),
        Expr::TryBlock(expr_try_block) => todo!(),
        Expr::Tuple(expr_tuple) => todo!(),
        Expr::Unary(expr_unary) => todo!(),
        Expr::Unsafe(expr_unsafe) => todo!(),
        Expr::Verbatim(token_stream) => todo!(),
        Expr::While(expr_while) => todo!(),
        Expr::Yield(expr_yield) => todo!(),
        _ => todo!(),
    }
}
