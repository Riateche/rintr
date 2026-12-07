//! The call site, as a `core::panic::Location`.

use {
    crate::{
        ErrorLevel, Result,
        builtins::{BuiltinFunctionInput, override_fn},
        context::LoadContext,
        definitions::ParameterValue,
        ensure,
        error::Context,
        execution::{MemoryRef, OwnedMemoryBuffer},
        global_caches::SourceLocation,
        layout::FieldMemoryLayout,
        packages::Definitions,
        type_::{Region, StructType, Type},
        well_known::WELL_KNOWN,
    },
    std::{ops::Range, sync::Arc},
};

pub fn override_location_intrinsics(context: &mut LoadContext) -> Result<()> {
    let layout = LocationLayout::new(context)?;
    override_fn(context, "core::intrinsics::caller_location", move |input| {
        caller_location(input, &layout)
    })
}

/// Where the fields of a `core::panic::Location` sit, resolved once at registration.
struct LocationLayout {
    size: usize,
    alignment: usize,
    /// `filename: NonNull<str>` -- a wide pointer, the address then the byte length.
    filename: Range<usize>,
    line: Range<usize>,
    column: Range<usize>,
}

impl LocationLayout {
    fn new(context: &LoadContext) -> Result<Self> {
        let definitions = context.definitions();
        // `Location<'a>`
        let type_ = Type::Struct(StructType::new(
            WELL_KNOWN.types.location.clone(),
            vec![ParameterValue::region(Region::Erased)],
        ));
        let layout = type_.memory_layout(definitions)?;
        let fields = &layout
            .kind
            .as_struct_or_tuple()
            .context(ErrorLevel::Detailed, "`Location` must be a struct")?
            .fields;
        let word = size_of::<usize>();
        // The fourth field, `_filename: PhantomData<&str>`, is zero-sized, so nothing writes
        // it and nothing here has to find it.
        Ok(Self {
            size: type_.byte_size(definitions)?,
            alignment: layout.alignment,
            filename: field(fields, "filename", 2 * word)?,
            line: field(fields, "line", size_of::<u32>())?,
            column: field(fields, "col", size_of::<u32>())?,
        })
    }
}

/// `caller_location()`: a `&'static Location` for the position the current frame reports.
///
/// A builtin runs without a frame of its own, so this reads the frame of the body that called
/// the intrinsic. For `Location::caller` -- which is `#[track_caller]` -- that is the position
/// its own caller was handed; for anything else there is nothing to report but the position of
/// this very call.
fn caller_location(
    input: BuiltinFunctionInput<'_, '_, '_>,
    layout: &LocationLayout,
) -> Result<MemoryRef> {
    input.ensure_arg_count(0, 0)?;
    let span = input.context.frame.caller_location().span().clone();
    let start = span.start();
    let key = SourceLocation {
        file: span.file().clone(),
        // `proc-macro2` counts lines from 1 and columns from 0; `Location` counts both from 1.
        line: u32::try_from(start.line).unwrap_or(u32::MAX),
        column: u32::try_from(start.column.saturating_add(1)).unwrap_or(u32::MAX),
    };
    let definitions = input.context.definitions;
    let location_buffer = definitions.global_caches.caller_locations.get_or_compute(
        &key,
        input.context.error_level,
        || build_location(&key, layout, definitions).map(Arc::new),
    )?;
    input
        .output_memory
        .store_and_clone(&location_buffer.buffer().range().start)
}

/// Lay out one `Location` in memory that outlives the call.
///
/// The buffer is held by a memo that is never cleared, which is what makes the reference the
/// program receives `'static`.
fn build_location(
    key: &SourceLocation,
    layout: &LocationLayout,
    context: Definitions<'_>,
) -> Result<OwnedMemoryBuffer> {
    // Interned alongside the program's string literals, so the file name has a single address
    // for the life of the interpreter -- the same thing that makes a `&'static str` static.
    let file = key.file.as_bytes();
    let filename_buffer =
        context
            .global_caches
            .byte_literals
            .get_or_compute(file, ErrorLevel::Detailed, || {
                let buffer = context.memory.allocate_buffer(file.len(), 1)?;
                buffer.as_ref().set_from_slice(file)?;
                Ok(Arc::new(buffer))
            })?;

    let buffer = context
        .memory
        .allocate_buffer(layout.size, layout.alignment)?;
    let memory = buffer.as_ref();
    let address_end = layout.filename.start + size_of::<usize>();
    memory
        .slice(layout.filename.start..address_end)?
        .store_value(&filename_buffer.buffer().range().start)?;
    memory
        .slice(address_end..layout.filename.end)?
        .store_value(&file.len())?;
    memory.slice(layout.line.clone())?.store_value(&key.line)?;
    memory
        .slice(layout.column.clone())?
        .store_value(&key.column)?;
    Ok(buffer)
}

/// The bytes `name` occupies, checked against the width that is going to be written to it.
fn field(fields: &[FieldMemoryLayout], name: &str, size: usize) -> Result<Range<usize>> {
    let field = fields
        .iter()
        .find(|field| field.name.as_ref().is_some_and(|ident| ident == name))
        .with_context(ErrorLevel::Detailed, || {
            format!("`Location` has no field `{name}`")
        })?;
    let field_size = field.layout.size.with_context(ErrorLevel::Detailed, || {
        format!("`Location::{name}` is unsized")
    })?;
    ensure!(
        field_size == size,
        ErrorLevel::Detailed,
        "`Location::{name}` is {field_size} bytes, expected {size}"
    );
    Ok(field.offset..field.offset + field_size)
}
