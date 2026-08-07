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
mod cast;
mod continue_;
mod control_flow;
mod field;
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
mod tuple;
mod type_inference;
mod unary;
mod while_;

pub use {
    binary::binary_op_to_trait,
    control_flow::ExpressionOutput,
    function_call::call_function,
    init_scopes::init_scopes_for_items,
    init_scopes::parse_visibility,
    method_call::find_matching_method,
    register_impls::register_impls,
    type_inference::{
        InferencePoint, infer_generic_params, syn_return_type_to_type, syn_type_to_type,
        syn_type_to_type_with_binding_frames,
    },
};

use {
    crate::{
        binding::BindingFrames,
        context::InterpreterContext,
        error::{Error, ErrorId, unsupported_with_detailed_level},
        executor::{
            assign::execute_assign_expression,
            binary::execute_binary_expression,
            block::{execute_block, execute_block_expression},
            break_::execute_break_expression,
            cast::execute_cast_expression,
            continue_::execute_continue_expression,
            field::execute_field_access,
            function_call::execute_function_call,
            if_::execute_if_expression,
            macro_::execute_macro,
            match_::execute_match_expression,
            method_call::execute_method_call,
            path::execute_path_expression,
            reference::execute_reference_expression,
            return_::execute_return_expression,
            struct_::execute_struct_expression,
            tuple::execute_tuple_expression,
            type_inference::check_type,
            unary::execute_unary_expression,
            while_::execute_while_expression,
        },
        scope_path::ScopePath,
        type_::{Type, TypeHint},
        value::ValueBox,
    },
    itertools::Itertools,
    std::fmt::Display,
    syn::{Expr, spanned::Spanned},
};

fn bool_value(value: &ValueBox, span: &impl Spanned) -> anyhow::Result<bool> {
    value
        .with(span, |value| value.downcast_ref::<bool>().copied())?
        .ok_or_else(|| {
            Error::new_with_detailed_level(
                ErrorId::TypeMismatch,
                span,
                format!(
                    "type mismatch: expected `{}`, provided `{}`",
                    Type::BOOL,
                    value.type_()
                ),
                "type mismatch",
            )
            .into()
        })
}

#[derive(Debug)]
pub struct ExecutionContext<'a, 'b> {
    pub interpreter: &'a InterpreterContext,
    pub binding_frames: &'b mut BindingFrames,
}

impl<'a, 'b> ExecutionContext<'a, 'b> {
    pub fn reborrow(&mut self) -> ExecutionContext<'_, '_> {
        ExecutionContext {
            interpreter: self.interpreter,
            binding_frames: self.binding_frames,
        }
    }
}

pub fn execute_expression(
    context: ExecutionContext<'_, '_>,
    scope_path: &ScopePath,
    expr: &Expr,
    type_hint: &TypeHint,
) -> anyhow::Result<ExpressionOutput> {
    let result = match expr {
        Expr::Array(expr_array) => {
            Err(unsupported_with_detailed_level(expr_array, "array expression").into())
        }
        Expr::Assign(expr_assign) => execute_assign_expression(context, scope_path, expr_assign),
        Expr::Async(expr_async) => {
            Err(unsupported_with_detailed_level(expr_async, "async block").into())
        }
        Expr::Await(expr_await) => {
            Err(unsupported_with_detailed_level(expr_await, "await expression").into())
        }
        Expr::Binary(expr_binary) => {
            execute_binary_expression(context, scope_path, expr_binary, type_hint)
        }
        Expr::Unary(expr_unary) => {
            execute_unary_expression(context, scope_path, expr_unary, type_hint)
        }
        Expr::Block(expr_block) => {
            execute_block_expression(context, scope_path, expr_block, type_hint)
        }
        Expr::Break(expr_break) => execute_break_expression(context, scope_path, expr_break),
        Expr::MethodCall(expr_call) => {
            execute_method_call(context, scope_path, expr_call, type_hint)
        }
        Expr::Call(expr_call) => execute_function_call(context, scope_path, expr_call, type_hint),
        Expr::Cast(expr_cast) => execute_cast_expression(context, scope_path, expr_cast, type_hint),
        Expr::Closure(expr_closure) => {
            Err(unsupported_with_detailed_level(expr_closure, "closure expression").into())
        }
        Expr::Const(expr_const) => execute_block(context, scope_path, &expr_const.block, type_hint),
        Expr::Continue(expr_continue) => execute_continue_expression(expr_continue),
        Expr::Field(expr_field) => execute_field_access(context, scope_path, expr_field, type_hint),
        Expr::ForLoop(expr_for_loop) => {
            Err(unsupported_with_detailed_level(expr_for_loop, "for loop").into())
        }
        Expr::Group(expr_group) => {
            Err(unsupported_with_detailed_level(expr_group, "group expression").into())
        }
        Expr::If(expr_if) => execute_if_expression(context, scope_path, expr_if, type_hint),
        Expr::Index(expr_index) => {
            Err(unsupported_with_detailed_level(expr_index, "index expression").into())
        }
        Expr::Infer(expr_infer) => {
            Err(unsupported_with_detailed_level(expr_infer, "`_` placeholder").into())
        }
        Expr::Let(expr_let) => {
            Err(unsupported_with_detailed_level(expr_let, "`let` expression").into())
        }
        Expr::Lit(expr_lit) => {
            literal::handle_literal_expression(expr_lit, type_hint).map(ExpressionOutput::Value)
        }
        Expr::Loop(expr_loop) => {
            Err(unsupported_with_detailed_level(expr_loop, "loop expression").into())
        }
        Expr::Macro(expr_macro) => execute_macro(context, scope_path, &expr_macro.mac, type_hint),
        Expr::Match(expr_match) => {
            execute_match_expression(context, scope_path, expr_match, type_hint)
        }
        Expr::Paren(expr_paren) => {
            execute_expression(context, scope_path, &expr_paren.expr, type_hint)
        }
        Expr::Path(expr_path) => execute_path_expression(context, scope_path, expr_path, type_hint)
            .map(ExpressionOutput::Value),
        Expr::Range(expr_range) => {
            Err(unsupported_with_detailed_level(expr_range, "range expression").into())
        }
        Expr::RawAddr(expr_raw_addr) => {
            Err(unsupported_with_detailed_level(expr_raw_addr, "raw address-of").into())
        }
        Expr::Reference(expr_reference) => {
            execute_reference_expression(context, scope_path, expr_reference, type_hint)
        }
        Expr::Repeat(expr_repeat) => {
            Err(unsupported_with_detailed_level(expr_repeat, "repeat expression").into())
        }
        Expr::Return(expr_return) => execute_return_expression(context, scope_path, expr_return),
        Expr::Struct(expr_struct) => {
            execute_struct_expression(context, scope_path, expr_struct, type_hint)
        }
        Expr::Try(expr_try) => {
            Err(unsupported_with_detailed_level(expr_try, "try `?` expression").into())
        }
        Expr::TryBlock(expr_try_block) => {
            Err(unsupported_with_detailed_level(expr_try_block, "try block").into())
        }
        Expr::Tuple(expr_tuple) => {
            execute_tuple_expression(context, scope_path, expr_tuple, type_hint)
        }
        Expr::Unsafe(expr_unsafe) => {
            execute_block(context, scope_path, &expr_unsafe.block, type_hint)
        }
        Expr::Verbatim(token_stream) => {
            Err(unsupported_with_detailed_level(token_stream, "verbatim expression").into())
        }
        Expr::While(expr_while) => {
            execute_while_expression(context, scope_path, expr_while, type_hint)
        }
        Expr::Yield(expr_yield) => {
            Err(unsupported_with_detailed_level(expr_yield, "yield expression").into())
        }
        other => Err(unsupported_with_detailed_level(other, "unknown expression kind").into()),
    };
    result?.check_type(type_hint, expr)
}

fn missing_fields_error_text<T: Display>(missing: &[T]) -> String {
    if missing.len() > 3 {
        let first_three = format!("`{}`", missing[..3].iter().format(", "));
        format!(
            "fields {} and {} other field{}",
            first_three,
            missing.len() - 3,
            (missing.len() - 3) > 1
        )
    } else if missing.len() > 1 {
        let except_last = format!("`{}`", missing[..missing.len() - 1].iter().format(", "));
        format!("fields {} and {}", except_last, missing.last().unwrap())
    } else {
        format!("field `{}`", missing[0])
    }
}

pub fn member_text(member: &syn::Member) -> String {
    match member {
        syn::Member::Named(ident) => ident.to_string(),
        syn::Member::Unnamed(index) => index.index.to_string(),
    }
}

fn is_int_literal(expr: &syn::Expr) -> bool {
    matches!(
        expr,
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Int(_),
            ..
        })
    )
}
