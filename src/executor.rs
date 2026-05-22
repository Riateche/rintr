#![allow(clippy::single_match)]

use {
    crate::{
        context::{Binding, EnumDef, FunctionContext, InterpreterContext, ScopeContext},
        error::ErrorKind,
        value::{BoolValue, EnumValue, U32Value, UnitValue, Value},
    },
    anyhow::ensure,
    quote::ToTokens,
    std::io::{Write, stdout},
    syn::{BinOp, Block, Expr, ExprLit, ExprMethodCall, ItemFn, Macro},
    tracing::warn,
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

fn execute_block_in_scope(context: &mut FunctionContext<'_>, block: &Block) -> anyhow::Result<()> {
    for stmt in &block.stmts {
        match stmt {
            syn::Stmt::Local(local) => match &local.pat {
                syn::Pat::Ident(pat_ident) => {
                    let init = local.init.as_ref().ok_or_else(|| {
                        ErrorKind::Unsupported("non-initialized binding".into()).with_span(local)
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
                pat => {
                    return Err(ErrorKind::Unsupported("non-ident binding pattern".into())
                        .with_span(pat)
                        .into());
                }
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
                                .with_span(v)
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
                execute_macro(context, &stmt_macro.mac)?;
            }
        }
    }
    Ok(())
}

fn execute_macro(context: &mut FunctionContext<'_>, mac: &Macro) -> anyhow::Result<()> {
    if mac.path.is_ident("println") {
        let args = mac.parse_body_with(
            syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated,
        )?;
        if args.len() != 2 {
            return Err(ErrorKind::Unsupported(
                "only `println!(\"{{}}\", x)` form is supported for now".into(),
            )
            .with_span(mac)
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
                .with_span(&args[0])
                .into());
            }
        };
        if format_str != "{}" {
            return Err(ErrorKind::Unsupported(
                "only `\"{}\"` format string is supported for now".into(),
            )
            .with_span(&args[0])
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
        .with_span(&mac.path)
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

fn execute_method_call(
    context: &mut FunctionContext<'_>,
    expr_call: &ExprMethodCall,
) -> anyhow::Result<Box<dyn Value>> {
    let receiver = execute_expression(context, &expr_call.receiver)?;
    let key = (receiver.type_(), expr_call.method.to_string());
    let Some(method) = context.interpreter.methods.get(&key).cloned() else {
        return Err(ErrorKind::UnresolvedName(expr_call.method.to_string())
            .with_span(&expr_call.method)
            .into());
    };
    if method.arguments.len() != expr_call.args.iter().count() {
        return Err(ErrorKind::InvalidNumberOfArguments {
            expected: method.arguments.len(),
            provided: expr_call.args.iter().count(),
        }
        .with_span(&expr_call.args)
        .into());
    }
    let mut args = vec![receiver];
    for (provided_arg, expected_arg) in expr_call.args.iter().zip(&method.arguments) {
        let value = execute_expression(context, provided_arg)?;
        if &value.type_() != expected_arg {
            return Err(ErrorKind::TypeMismatch {
                expected: expected_arg.clone(),
                provided: value.type_(),
            }
            .with_span(provided_arg)
            .into());
        }
        args.push(value);
    }
    match method.kind {
        crate::method::MethodKind::Normal(_item_fn) => {
            Err(ErrorKind::Unsupported("method call".into())
                .with_span(expr_call)
                .into())
        }
        crate::method::MethodKind::Builtin(f) => Ok(f(&args)),
    }
}

fn handle_literal_expression(expr: &ExprLit) -> anyhow::Result<Box<dyn Value>> {
    match &expr.lit {
        syn::Lit::Str(lit_str) => Err(ErrorKind::Unsupported("string literal".into())
            .with_span(lit_str)
            .into()),
        syn::Lit::ByteStr(lit_byte_str) => {
            Err(ErrorKind::Unsupported("byte-string literal".into())
                .with_span(lit_byte_str)
                .into())
        }
        syn::Lit::CStr(lit_cstr) => Err(ErrorKind::Unsupported("C string literal".into())
            .with_span(lit_cstr)
            .into()),
        syn::Lit::Byte(lit_byte) => Err(ErrorKind::Unsupported("byte literal".into())
            .with_span(lit_byte)
            .into()),
        syn::Lit::Char(lit_char) => Err(ErrorKind::Unsupported("char literal".into())
            .with_span(lit_char)
            .into()),
        syn::Lit::Int(lit_int) => match lit_int.suffix() {
            "u32" => {
                let v: u32 = lit_int
                    .base10_parse()
                    .map_err(|e| ErrorKind::Other(e.to_string()).with_span(lit_int))?;
                Ok(Box::new(U32Value(v)))
            }
            unknown => Err(
                ErrorKind::Unsupported(format!("literal suffix `{unknown}`"))
                    .with_span(lit_int)
                    .into(),
            ),
        },
        syn::Lit::Float(lit_float) => Err(ErrorKind::Unsupported("float literal".into())
            .with_span(lit_float)
            .into()),
        syn::Lit::Bool(lit_bool) => Ok(Box::new(BoolValue(lit_bool.value))),
        syn::Lit::Verbatim(literal) => Err(ErrorKind::Unsupported("verbatim literal".into())
            .with_span(literal)
            .into()),
        other => Err(ErrorKind::Unsupported("literal kind".into())
            .with_span(other)
            .into()),
    }
}

fn execute_expression(
    context: &mut FunctionContext<'_>,
    expr: &Expr,
) -> anyhow::Result<Box<dyn Value>> {
    match expr {
        Expr::Array(expr_array) => Err(ErrorKind::Unsupported("array expression".into())
            .with_span(expr_array)
            .into()),
        Expr::Assign(expr_assign) => Err(ErrorKind::Unsupported("assignment".into())
            .with_span(expr_assign)
            .into()),
        Expr::Async(expr_async) => Err(ErrorKind::Unsupported("async block".into())
            .with_span(expr_async)
            .into()),
        Expr::Await(expr_await) => Err(ErrorKind::Unsupported("await expression".into())
            .with_span(expr_await)
            .into()),
        Expr::Binary(expr) => {
            let left = execute_expression(context, &expr.left)?;
            let right = execute_expression(context, &expr.right)?;
            let op_name = match expr.op {
                BinOp::Add(_) => "add",
                BinOp::BitOr(_) => "bitor",
                BinOp::BitAnd(_) => "bitand",
                BinOp::BitXor(_) => "bitxor",
                _ => {
                    return Err(ErrorKind::Unsupported("binary operation".into())
                        .with_span(&expr.op)
                        .into());
                }
            };
            let key = (left.type_(), op_name.to_string());
            let method = context
                .interpreter
                .methods
                .get(&key)
                .cloned()
                .filter(|m| m.arguments.len() == 1 && m.arguments[0] == right.type_());
            let Some(method) = method else {
                let op = expr.op.to_token_stream().to_string();
                let msg = format!(
                    "no implementation for `{}` {} `{}`",
                    left.type_(),
                    op,
                    right.type_()
                );
                return Err(ErrorKind::Unsupported(msg).with_span(expr).into());
            };
            let args = vec![left, right];
            match method.kind {
                crate::method::MethodKind::Normal(_item_fn) => {
                    Err(ErrorKind::Unsupported("non-builtin operator".into())
                        .with_span(expr)
                        .into())
                }
                crate::method::MethodKind::Builtin(f) => Ok(f(&args)),
            }
        }
        Expr::Block(expr_block) => Err(ErrorKind::Unsupported("block expression".into())
            .with_span(expr_block)
            .into()),
        Expr::Break(expr_break) => Err(ErrorKind::Unsupported("break expression".into())
            .with_span(expr_break)
            .into()),
        Expr::MethodCall(expr_call) => execute_method_call(context, expr_call),
        Expr::Cast(expr_cast) => Err(ErrorKind::Unsupported("cast expression".into())
            .with_span(expr_cast)
            .into()),
        Expr::Closure(expr_closure) => Err(ErrorKind::Unsupported("closure expression".into())
            .with_span(expr_closure)
            .into()),
        Expr::Const(expr_const) => Err(ErrorKind::Unsupported("const block".into())
            .with_span(expr_const)
            .into()),
        Expr::Continue(expr_continue) => Err(ErrorKind::Unsupported("continue expression".into())
            .with_span(expr_continue)
            .into()),
        Expr::Field(expr_field) => Err(ErrorKind::Unsupported("field access".into())
            .with_span(expr_field)
            .into()),
        Expr::ForLoop(expr_for_loop) => Err(ErrorKind::Unsupported("for loop".into())
            .with_span(expr_for_loop)
            .into()),
        Expr::Group(expr_group) => Err(ErrorKind::Unsupported("group expression".into())
            .with_span(expr_group)
            .into()),
        Expr::If(expr_if) => Err(ErrorKind::Unsupported("if expression".into())
            .with_span(expr_if)
            .into()),
        Expr::Index(expr_index) => Err(ErrorKind::Unsupported("index expression".into())
            .with_span(expr_index)
            .into()),
        Expr::Infer(expr_infer) => Err(ErrorKind::Unsupported("`_` placeholder".into())
            .with_span(expr_infer)
            .into()),
        Expr::Let(expr_let) => Err(ErrorKind::Unsupported("`let` expression".into())
            .with_span(expr_let)
            .into()),
        Expr::Lit(expr_lit) => handle_literal_expression(expr_lit),
        Expr::Loop(expr_loop) => Err(ErrorKind::Unsupported("loop expression".into())
            .with_span(expr_loop)
            .into()),
        Expr::Macro(expr_macro) => {
            execute_macro(context, &expr_macro.mac)?;
            Ok(Box::new(UnitValue))
        }
        Expr::Match(expr_match) => {
            let value = execute_expression(context, &expr_match.expr)?;
            for arm in &expr_match.arms {
                let matched = match &arm.pat {
                    syn::Pat::Wild(_) => true,
                    syn::Pat::Path(pat_path)
                        if pat_path.qself.is_none()
                            && let [
                                syn::PathSegment {
                                    ident: type_name,
                                    arguments: syn::PathArguments::None,
                                },
                                syn::PathSegment {
                                    ident: variant_name,
                                    arguments: syn::PathArguments::None,
                                },
                            ] = pat_path.path.segments.iter().collect::<Vec<_>>().as_slice() =>
                    {
                        value.downcast_ref::<EnumValue>().is_some_and(|e| {
                            *type_name == e.type_name && *variant_name == e.variant
                        })
                    }
                    _ => {
                        return Err(ErrorKind::Unsupported("match pattern".into())
                            .with_span(&arm.pat)
                            .into());
                    }
                };
                if matched {
                    return execute_expression(context, &arm.body);
                }
            }
            Ok(Box::new(UnitValue))
        }
        Expr::Paren(expr_paren) => Err(ErrorKind::Unsupported("parenthesized expression".into())
            .with_span(expr_paren)
            .into()),
        Expr::Path(expr_path) => {
            if expr_path.qself.is_some() {
                return Err(ErrorKind::Unsupported("qualified paths".into())
                    .with_span(expr_path)
                    .into());
            }
            if expr_path.path.leading_colon.is_some() {
                return Err(ErrorKind::Unsupported("absolute paths".into())
                    .with_span(&expr_path.path)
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
                    .with_span(&segments[1].ident)
                    .into());
                }
            }
            if segments.len() != 1 {
                return Err(ErrorKind::Unsupported("multi-segment paths".into())
                    .with_span(&expr_path.path)
                    .into());
            }
            let segment = &segments[0];
            if !matches!(segment.arguments, syn::PathArguments::None) {
                return Err(ErrorKind::Unsupported("path arguments".into())
                    .with_span(&segment.arguments)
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
                .ok_or_else(|| ErrorKind::UnresolvedName(ident.to_string()).with_span(ident))?;

            Ok(binding.value.clone_box())
        }
        Expr::Range(expr_range) => Err(ErrorKind::Unsupported("range expression".into())
            .with_span(expr_range)
            .into()),
        Expr::RawAddr(expr_raw_addr) => Err(ErrorKind::Unsupported("raw address-of".into())
            .with_span(expr_raw_addr)
            .into()),
        Expr::Reference(expr_reference) => {
            Err(ErrorKind::Unsupported("reference expression".into())
                .with_span(expr_reference)
                .into())
        }
        Expr::Repeat(expr_repeat) => Err(ErrorKind::Unsupported("repeat expression".into())
            .with_span(expr_repeat)
            .into()),
        Expr::Return(expr_return) => Err(ErrorKind::Unsupported("return expression".into())
            .with_span(expr_return)
            .into()),
        Expr::Struct(expr_struct) => Err(ErrorKind::Unsupported("struct expression".into())
            .with_span(expr_struct)
            .into()),
        Expr::Try(expr_try) => Err(ErrorKind::Unsupported("try `?` expression".into())
            .with_span(expr_try)
            .into()),
        Expr::TryBlock(expr_try_block) => Err(ErrorKind::Unsupported("try block".into())
            .with_span(expr_try_block)
            .into()),
        Expr::Tuple(expr_tuple) => Err(ErrorKind::Unsupported("tuple expression".into())
            .with_span(expr_tuple)
            .into()),
        Expr::Unary(expr_unary) => Err(ErrorKind::Unsupported("unary expression".into())
            .with_span(expr_unary)
            .into()),
        Expr::Unsafe(expr_unsafe) => Err(ErrorKind::Unsupported("unsafe block".into())
            .with_span(expr_unsafe)
            .into()),
        Expr::Verbatim(token_stream) => Err(ErrorKind::Unsupported("verbatim expression".into())
            .with_span(token_stream)
            .into()),
        Expr::While(expr_while) => Err(ErrorKind::Unsupported("while loop".into())
            .with_span(expr_while)
            .into()),
        Expr::Yield(expr_yield) => Err(ErrorKind::Unsupported("yield expression".into())
            .with_span(expr_yield)
            .into()),
        other => Err(ErrorKind::Unsupported("unknown expression kind".into())
            .with_span(other)
            .into()),
    }
}

pub fn register_items(
    interpreter: &mut InterpreterContext,
    items: &[syn::Item],
) -> anyhow::Result<()> {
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
                                .with_span(v)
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
            _ => {
                warn!(?item, "unsupported item");
            }
        }
    }
    Ok(())
}

pub fn register_methods(
    _interpreter: &mut InterpreterContext,
    items: &[syn::Item],
) -> anyhow::Result<()> {
    for item in items {
        match item {
            syn::Item::Impl(item_impl) => {
                // TODO: parse methods and store them in context
                return Err(ErrorKind::Unsupported("impl".into())
                    .with_span(item_impl)
                    .into());
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use {
        crate::{
            Interpreter, context::FunctionContext, executor::execute_block, source::SourceKind,
            span::parse_tokens,
        },
        anyhow::{Context, ensure},
    };

    #[test]
    fn check_scope_balance() -> anyhow::Result<()> {
        crate::tracing::init_for_test();
        let mut interpreter = Interpreter::new();

        let source_code = r#"
fn main() {
    let a = 1_u32;
    let b = 2_u32;
    println!("{}", a + b);
}"#;
        let source = interpreter
            .context
            .source_storage
            .add(SourceKind::UnnamedFragment, source_code.into())?;

        let tokens = parse_tokens(&source)?;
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
