//! Executing Rust code.
//!
//! Main stages of loading and preprocessing the code:
//!
//! 1. **Tokenization**: using `proc-macro2-send`.
//! 2. **Syntax tree parsing**: using `syn-send`.
//! 3. **Scope initialization**: we determine `ScopePath` and create a `Scope` for every
//!    syntactic structure that has significance in name resolution: module, type, trait,
//!    impl block, function, closure, block, etc. During that phase, we also
//!    create namespace items for all encountered declarations (except imports).
//! 4. **Import resolution**: we process `use` statements and insert new namespace items
//!    created by them. (Note: for glob imports, we only resolve the base path, but we don't insert
//!    namespace items.)
//! 5. **Impl registration**: now that we can parse type and trait references in the code,
//!    we enumerate items in `impl` blocks and place them in namespaces
//!    or in the method registry or trait impl registry, depending on the item types.
//! 6. **Execution**: with namespaces and method/impl registries fully initialized, we're
//!    prepared to execute any function. Full item definitions will be lazily initialized when
//!    encountered.

mod assign;
mod binary;
mod block;
mod break_;
mod continue_;
mod control_flow;
mod function_call;
mod if_;
mod init_scopes;
mod literal;
mod macro_;
mod match_;
mod method_call;
mod path;
mod reference;
mod register_impls;
mod return_;
mod struct_;
mod type_inference;
mod unary;
mod while_;

pub use {
    control_flow::ExpressionOutput,
    function_call::call_function,
    init_scopes::init_scopes_for_items,
    register_impls::register_impls,
    type_inference::{syn_return_type_to_type, syn_type_to_type},
};

use {
    crate::{
        context::InterpreterContext,
        definitions::{FunctionDefinition, GenericTypeParameter, MethodDefinition},
        error::{Error, ErrorId, unsupported},
        executor::{
            assign::execute_assign_expression, binary::execute_binary_expression,
            block::execute_block_expression, break_::execute_break_expression,
            continue_::execute_continue_expression, function_call::execute_function_call,
            if_::execute_if_expression, macro_::execute_macro, match_::execute_match_expression,
            method_call::execute_method_call, path::execute_path_expression,
            reference::execute_reference_expression, return_::execute_return_expression,
            struct_::execute_struct_expression, type_inference::check_type,
            unary::execute_unary_expression, while_::execute_while_expression,
        },
        scope_path::ScopePath,
        type_::{Type, TypeHint},
        value::ValueBox,
    },
    syn::{Expr, spanned::Spanned},
};

fn bool_value(value: &ValueBox, span: &impl Spanned) -> anyhow::Result<bool> {
    value
        .with(span, |value| value.downcast_ref::<bool>().copied())?
        .ok_or_else(|| {
            Error::new(
                ErrorId::TypeMismatch,
                span,
                format!(
                    "type mismatch: expected {}, provided {}",
                    Type::Bool,
                    value.type_()
                ),
                "type mismatch",
            )
            .into()
        })
}

pub fn execute_expression(
    context: &mut InterpreterContext,
    scope_path: &ScopePath,
    expr: &Expr,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let result = match expr {
        Expr::Array(expr_array) => Err(unsupported(expr_array, "array expression").into()),
        Expr::Assign(expr_assign) => execute_assign_expression(context, scope_path, expr_assign),
        Expr::Async(expr_async) => Err(unsupported(expr_async, "async block").into()),
        Expr::Await(expr_await) => Err(unsupported(expr_await, "await expression").into()),
        Expr::Binary(expr_binary) => execute_binary_expression(context, scope_path, expr_binary),
        Expr::Unary(expr_unary) => execute_unary_expression(context, scope_path, expr_unary),
        Expr::Block(expr_block) => {
            execute_block_expression(context, scope_path, expr_block, type_hint)
        }
        Expr::Break(expr_break) => execute_break_expression(context, scope_path, expr_break),
        Expr::MethodCall(expr_call) => {
            execute_method_call(context, scope_path, expr_call, type_hint)
        }
        Expr::Call(expr_call) => execute_function_call(context, scope_path, expr_call, type_hint),
        Expr::Cast(expr_cast) => Err(unsupported(expr_cast, "cast expression").into()),
        Expr::Closure(expr_closure) => Err(unsupported(expr_closure, "closure expression").into()),
        Expr::Const(expr_const) => Err(unsupported(expr_const, "const block").into()),
        Expr::Continue(expr_continue) => execute_continue_expression(expr_continue),
        Expr::Field(expr_field) => Err(unsupported(expr_field, "field access").into()),
        Expr::ForLoop(expr_for_loop) => Err(unsupported(expr_for_loop, "for loop").into()),
        Expr::Group(expr_group) => Err(unsupported(expr_group, "group expression").into()),
        Expr::If(expr_if) => execute_if_expression(context, scope_path, expr_if, type_hint),
        Expr::Index(expr_index) => Err(unsupported(expr_index, "index expression").into()),
        Expr::Infer(expr_infer) => Err(unsupported(expr_infer, "`_` placeholder").into()),
        Expr::Let(expr_let) => Err(unsupported(expr_let, "`let` expression").into()),
        Expr::Lit(expr_lit) => {
            literal::handle_literal_expression(expr_lit, type_hint).map(ExpressionOutput::Value)
        }
        Expr::Loop(expr_loop) => Err(unsupported(expr_loop, "loop expression").into()),
        Expr::Macro(expr_macro) => execute_macro(context, scope_path, &expr_macro.mac, type_hint),
        Expr::Match(expr_match) => {
            execute_match_expression(context, scope_path, expr_match, type_hint)
        }
        Expr::Paren(expr_paren) => {
            execute_expression(context, scope_path, &expr_paren.expr, type_hint)
        }
        Expr::Path(expr_path) => execute_path_expression(context, scope_path, expr_path, type_hint)
            .map(ExpressionOutput::Value),
        Expr::Range(expr_range) => Err(unsupported(expr_range, "range expression").into()),
        Expr::RawAddr(expr_raw_addr) => Err(unsupported(expr_raw_addr, "raw address-of").into()),
        Expr::Reference(expr_reference) => {
            execute_reference_expression(context, scope_path, expr_reference, type_hint)
        }
        Expr::Repeat(expr_repeat) => Err(unsupported(expr_repeat, "repeat expression").into()),
        Expr::Return(expr_return) => execute_return_expression(context, scope_path, expr_return),
        Expr::Struct(expr_struct) => execute_struct_expression(context, scope_path, expr_struct),
        Expr::Try(expr_try) => Err(unsupported(expr_try, "try `?` expression").into()),
        Expr::TryBlock(expr_try_block) => Err(unsupported(expr_try_block, "try block").into()),
        Expr::Tuple(expr_tuple) => {
            if expr_tuple.elems.is_empty() {
                Ok(ExpressionOutput::Value(ValueBox::new(())))
            } else {
                Err(unsupported(expr_tuple, "tuple expression").into())
            }
        }
        Expr::Unsafe(expr_unsafe) => Err(unsupported(expr_unsafe, "unsafe block").into()),
        Expr::Verbatim(token_stream) => {
            Err(unsupported(token_stream, "verbatim expression").into())
        }
        Expr::While(expr_while) => {
            execute_while_expression(context, scope_path, expr_while, type_hint)
        }
        Expr::Yield(expr_yield) => Err(unsupported(expr_yield, "yield expression").into()),
        other => Err(unsupported(other, "unknown expression kind").into()),
    };
    result?.check_type(type_hint, expr)
}

#[derive(Debug)]
enum FunctionOrMethod<'a> {
    Function(&'a FunctionDefinition),
    Method(&'a MethodDefinition),
}

impl<'a> FunctionOrMethod<'a> {
    fn argument_types(&self) -> &[Type] {
        match self {
            FunctionOrMethod::Function(function) => function.fn_type().arguments(),
            FunctionOrMethod::Method(method) => method.arguments(),
        }
    }

    fn return_type(&self) -> &Type {
        match self {
            FunctionOrMethod::Function(function) => function.fn_type().return_type(),
            FunctionOrMethod::Method(method) => method.return_type(),
        }
    }

    fn generics(&self) -> &[GenericTypeParameter] {
        match self {
            FunctionOrMethod::Function(function) => function.generics(),
            FunctionOrMethod::Method(method) => method.generics(),
        }
    }

    fn impl_generics(&self) -> &[GenericTypeParameter] {
        let function = match self {
            FunctionOrMethod::Function(function) => function,
            FunctionOrMethod::Method(method) => method.as_function(),
        };
        function.impl_generics()
    }

    fn description_for_error(&self) -> String {
        match self {
            FunctionOrMethod::Function(function) => format!("function `{}`", function.ident()),
            FunctionOrMethod::Method(method) => format!("method `{}`", method.ident()),
        }
    }
}

#[cfg(test)]
mod tests {
    use {
        crate::{
            DEFAULT_PACKAGE_ID, Interpreter,
            executor::block::execute_block,
            parser::parse_tokens,
            type_::{Type, TypeHint},
        },
        anyhow::Context,
    };

    #[test]
    fn check_scope_balance() -> anyhow::Result<()> {
        crate::tracing::init_for_test();
        let mut interpreter = Interpreter::builder()
            .set_cache_enabled(false)
            .capture_stdout(true)
            .build();

        let source_code = r#"
fn main() {
    let a = 1_u32;
    let b = 2_u32;
    println!("{}", a + b);
}"#;

        let tokens = parse_tokens("<unnamed>", source_code)?;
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

        let path = DEFAULT_PACKAGE_ID.root_scope_path();
        execute_block(
            &mut interpreter.context,
            &path,
            &main_fn.block,
            &TypeHint::Exact(Type::Unit),
        )?;
        Ok(())
    }
}
