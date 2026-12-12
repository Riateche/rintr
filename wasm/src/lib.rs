//! rintr as a WebAssembly module (`wasm32-wasip1`), for the demo page in `web/`.
//!
//! The interface is a few C ABI functions. The interpreted program's output goes to stdout
//! and errors go to stderr, both of which the host receives through WASI's `fd_write`.

use {
    proc_macro2::Span,
    rintr::{
        ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, DEFAULT_PACKAGE_ID, Error, ExecutionOptions,
        Interpreter, PackageConfig, Result, ThreadLocalConfig, with_thread_local_config,
    },
    std::{
        alloc::{Layout, alloc, dealloc},
        slice,
        sync::OnceLock,
    },
    syn::Ident,
};

static INTERPRETER: OnceLock<Interpreter> = OnceLock::new();

/// Allocate `len` bytes for the host to write a program's source into.
#[unsafe(no_mangle)]
pub extern "C" fn rintr_alloc(len: usize) -> *mut u8 {
    if len == 0 {
        return std::ptr::dangling_mut();
    }
    let layout = Layout::array::<u8>(len).expect("source is too long");
    // SAFETY: `layout` has a non-zero size.
    unsafe { alloc(layout) }
}

/// Free a buffer returned by [`rintr_alloc`].
///
/// # Safety
///
/// `ptr` must come from `rintr_alloc(len)` and must not be used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rintr_free(ptr: *mut u8, len: usize) {
    if len == 0 {
        return;
    }
    let layout = Layout::array::<u8>(len).expect("source is too long");
    // SAFETY: the caller guarantees that `ptr` was allocated with this layout.
    unsafe { dealloc(ptr, layout) }
}

/// Load `core` and `alloc`. Takes seconds; must succeed before [`rintr_run`] is called.
///
/// Returns 0 on success. On failure, the error is written to stderr.
#[unsafe(no_mangle)]
pub extern "C" fn rintr_init() -> i32 {
    if INTERPRETER.get().is_some() {
        return 0;
    }
    match Interpreter::builder().set_cache_enabled(false).build() {
        Ok(interpreter) => {
            let _ = INTERPRETER.set(interpreter);
            0
        }
        Err(error) => report(&error),
    }
}

/// Run a program: `len` bytes of UTF-8 source code at `ptr`.
///
/// Returns 0 on success. On failure, the error is written to stderr.
///
/// # Safety
///
/// `ptr` must point to `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rintr_run(ptr: *const u8, len: usize) -> i32 {
    // SAFETY: the caller guarantees that the range is readable.
    let code = unsafe { slice::from_raw_parts(ptr, len) };
    let Ok(code) = str::from_utf8(code) else {
        eprintln!("Error: source code is not valid UTF-8");
        return 1;
    };
    let Some(interpreter) = INTERPRETER.get() else {
        eprintln!("Error: interpreter is not initialized");
        return 1;
    };
    match run(interpreter, code) {
        Ok(()) => 0,
        Err(error) => report(&error),
    }
}

fn run(interpreter: &Interpreter, code: &str) -> Result<()> {
    // The previous program stays loaded until the next one replaces it.
    if interpreter.has_package(&DEFAULT_PACKAGE_ID) {
        interpreter.remove_package(&DEFAULT_PACKAGE_ID)?;
    }
    let core_dependency_config = interpreter.package_as_dependency_config(&CORE_PACKAGE_ID)?;
    let alloc_dependency_config = interpreter
        .package_as_dependency_config(&ALLOC_PACKAGE_ID)?
        .without_extern_prelude();
    interpreter.load_package(
        PackageConfig {
            package_id: DEFAULT_PACKAGE_ID.clone(),
            crate_name: Ident::new(DEFAULT_PACKAGE_ID.display(), Span::call_site()),
            overflow_checks: false,
            test: false,
            borrow_check: true,
            dependencies: [
                ("core".to_owned(), core_dependency_config),
                ("alloc".to_owned(), alloc_dependency_config),
            ]
            .into_iter()
            .collect(),
        },
        "main.rs",
        code,
        false,
    )?;
    interpreter.execute_entry_point(&DEFAULT_PACKAGE_ID, &ExecutionOptions::default())
}

fn report(error: &Error) -> i32 {
    let config = ThreadLocalConfig {
        suppress_color: true,
        suppress_backtrace: true,
    };
    eprintln!("{}", with_thread_local_config(config, || error.to_string()));
    1
}
