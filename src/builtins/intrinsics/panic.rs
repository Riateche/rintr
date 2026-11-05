//! The panic handler, which `core` declares and the panic runtime provides.
//!
//! A real program gets `panic_impl` from `std` (or from a `#[panic_handler]` of its own),
//! which formats the message, prints it with the panic location and a backtrace, runs the
//! panic hook and unwinds. Here a panic ends the program instead: the message becomes an
//! interpreter error, and none of the rest is reproduced.
//!
//! `panic_nounwind_fmt` declares a second `panic_impl` of its own, which is not overridden:
//! it sits inside a nested function, where the enclosing scopes have no names to reach it by.

use {
    crate::{
        Error, ErrorId, ErrorLevel, Result, bail,
        builtins::{BuiltinFunctionInput, function_item, override_fn_in_scope},
        context::InterpreterContext,
        definitions::{FunctionDefinition, Knowns},
        error::Context,
        execution::{ExecutionContext, MemoryRef, call_function},
        packages::{Definitions, TraitRequest},
        scope_path::{ScopePath, ScopePathComponent},
        type_::{Type, load_pointee},
        well_known::WELL_KNOWN,
    },
    proc_macro2::Span,
    std::borrow::Cow,
    syn::Ident,
};

pub fn override_panic_intrinsics(context: &mut InterpreterContext) -> Result<()> {
    // `panic_impl` is declared in an `extern` block inside the body of `panic_fmt`.
    let panic_fmt = ScopePath::parse_std_module_path("core::panicking")?
        .join(ScopePathComponent::Function(ident("panic_fmt")));
    let format = function_item(
        context,
        &ScopePath::parse_std_module_path("alloc::fmt")?,
        &ident("format"),
    )?
    .definition(context.definitions(), ErrorLevel::Detailed)?;

    override_fn_in_scope(context, &panic_fmt, &ident("panic_impl"), move |input| {
        panic_impl(input, &format)
    })
}

/// `panic_impl(info)`: report the panic and end the program.
fn panic_impl(
    mut input: BuiltinFunctionInput<'_, '_, '_>,
    format: &FunctionDefinition,
) -> Result<MemoryRef> {
    input.ensure_arg_count(0, 1)?;
    let message = panic_message(&mut input, format)?;
    // `panic_fmt` is `#[track_caller]`, so the location its frame reports is where the
    // program panicked -- a better thing to point at than the call inside `core`.
    bail!(Error::new(
        ErrorId::Panicked,
        input.context.frame.caller_location().span(),
        format!("panicked: {message}"),
        "panicked here",
        input.context.error_level,
    ))
}

/// The panic message, formatted the way `format!` would.
fn panic_message(
    input: &mut BuiltinFunctionInput<'_, '_, '_>,
    format: &FunctionDefinition,
) -> Result<String> {
    let definitions = input.context.definitions;
    let span = input.call_span;

    let info_ref = input
        .fn_type
        .arguments()
        .first()
        .and_then(Type::as_ref_type)
        .context(ErrorLevel::Detailed, "`panic_impl` takes a `&PanicInfo`")?;
    let (info, info_type) =
        load_pointee(&input.arguments[0].value, info_ref.target(), definitions)?;
    // `PanicInfo::message` is a `&Arguments`, and `format` takes the `Arguments` by value.
    let (message, message_type) = field(&info, &info_type, "message", definitions)?;
    let message_ref = message_type.as_ref_type().context(
        ErrorLevel::Detailed,
        "`PanicInfo::message` is not a reference",
    )?;
    let (arguments, _) = load_pointee(&message, message_ref.target(), definitions)?;

    let string_type = format.fn_type().return_type().clone();
    let string_layout = string_type.memory_layout(definitions)?;
    let string = definitions.memory.allocate_buffer(
        string_layout
            .size
            .context(ErrorLevel::Detailed, "`format` returned an unsized value")?,
        string_layout.alignment,
    )?;
    call_function(
        input.context,
        format,
        vec![(Cow::Borrowed(span), arguments)],
        &string.as_ref(),
        span,
        None,
    )?;
    string_contents(input.context, &string.as_ref(), &string_type, span)
}

/// The text of an interpreted `String`.
///
/// Read through the type's `Deref`, which yields the `&str` the text is held in: following
/// one pointer, rather than knowing how a `String` is laid out. The `String` itself is left
/// as it is -- every caller so far is on its way out of the program.
fn string_contents(
    context: &mut ExecutionContext<'_, '_>,
    string: &MemoryRef,
    string_type: &Type,
    span: &Span,
) -> Result<String> {
    let definitions = context.definitions;
    let deref = definitions.trait_impl(
        string_type,
        TraitRequest::Path(&WELL_KNOWN.traits.deref),
        &Knowns::EMPTY,
        ErrorLevel::Detailed,
    )?;
    let deref = deref.method(&ident("deref"))?.as_function();
    let reference = definitions
        .memory
        .allocate_buffer(size_of::<usize>(), align_of::<usize>())?;
    reference.as_ref().store_value(&string.addr())?;
    let text_type = deref.fn_type().return_type().clone();
    let text_layout = text_type.memory_layout(definitions)?;
    let text = definitions.memory.allocate_buffer(
        text_layout
            .size
            .context(ErrorLevel::Detailed, "`deref` returned an unsized value")?,
        text_layout.alignment,
    )?;
    call_function(
        context,
        deref,
        vec![(Cow::Borrowed(span), reference.as_ref())],
        &text.as_ref(),
        span,
        None,
    )?;
    text_type.display_value(&text.as_ref(), definitions)
}

/// The memory of the field `name` of `type_`, and the field's own type.
fn field(
    memory: &MemoryRef,
    type_: &Type,
    name: &str,
    context: Definitions<'_>,
) -> Result<(MemoryRef, Type)> {
    let layout = type_.memory_layout(context)?;
    let field = layout
        .kind
        .as_struct_or_tuple()
        .with_context(ErrorLevel::Detailed, || {
            format!("`{type_}` is not a struct")
        })?
        .fields
        .iter()
        .find(|field| field.name.as_ref().is_some_and(|ident| ident == name))
        .with_context(ErrorLevel::Detailed, || {
            format!("`{type_}` has no field `{name}`")
        })?;
    let size = field.layout.size.with_context(ErrorLevel::Detailed, || {
        format!("`{type_}::{name}` is unsized")
    })?;
    Ok((
        memory.slice(field.offset..field.offset + size)?,
        field.type_.clone(),
    ))
}

fn ident(name: &str) -> Ident {
    Ident::new(name, Span::call_site())
}
