//! `core::__rintr`: functions the interpreter declares itself, for macro expansions to call.
//!
//! These stand in for `std` until it is supported. They live in `core` so that every
//! package can reach them, which is also why their signatures cannot name an `alloc` type.

use {
    super::override_fn,
    crate::{
        CORE_PACKAGE_ID, Result,
        context::InterpreterContext,
        error::{Context, ErrorLevel},
        execution::MemoryRef,
        type_::{Type, load_pointee},
    },
};

/// The declarations, each given a native body by [`override_rintr_builtins`].
const RINTR_MODULE: &str = "\
pub mod __rintr {
    pub fn println(_text: &str) {}
}
";

/// Declare `core::__rintr`. See [`register_compiler_generated_impls`](super::register_compiler_generated_impls).
pub fn register_rintr_module(context: &mut InterpreterContext) -> Result<()> {
    context.load_str_from_source(&CORE_PACKAGE_ID.root_scope_path(), "rintr.rs", RINTR_MODULE)
}

pub fn override_rintr_builtins(context: &mut InterpreterContext) -> Result<()> {
    // `println(text)`: print the text and a newline, as `println_old!` does.
    override_fn(context, "core::__rintr::println", |input| {
        input.ensure_arg_count(0, 1)?;
        let (text, _) = load_pointee(
            &input.arguments[0].value,
            &Type::Str,
            input.context.definitions,
        )?;
        let text = String::from_utf8(text.load_bytes()?)
            .context(ErrorLevel::Detailed, "invalid UTF-8 in `str`")?;
        input.context.print_line(text, input.call_span)?;
        Ok(MemoryRef::empty())
    })
}
