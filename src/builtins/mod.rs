//! Native functions and built-in types necessary for the most fundamental operations.

mod intrinsics;
mod operators;
mod rintr;
mod type_to_const_rintr_type;

pub(crate) use self::intrinsics::with_integer_type;
pub use self::operators::override_function_substitution;

use {
    crate::{
        ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, PackageId, STD_PACKAGE_ID, bail,
        builtins::{
            intrinsics::override_intrinsics,
            operators::override_operators,
            rintr::{override_rintr_builtins, register_rintr_module},
        },
        context::LoadContext,
        definitions::{FunctionItem, ParameterValue},
        ensure,
        error::{Context, Error, ErrorId, ErrorLevel, Result, WithErrSpan},
        execution::{ExecutionContext, MemoryRef},
        namespace::{TypeNamespaceItem, TypeNamespaceItemKind, Visibility},
        package::Package,
        package_config::PackageConfig,
        package_id::LANGUAGE_PRELUDE_PACKAGE_ID,
        path_resolver::{PathContext, resolve_path_as_module},
        scope_path::{ScopePath, ScopePathComponent},
        type_::{FnType, Type},
        well_known::WELL_KNOWN,
    },
    proc_macro2::Span,
    std::{borrow::Cow, sync::Arc},
    syn::Ident,
};

#[derive(Debug)]
pub struct BuiltinFunctionArgument<'a> {
    pub span: Cow<'a, Span>,
    pub value: MemoryRef,
}

#[derive(Debug)]
pub struct BuiltinFunctionInput<'a, 'b, 'c> {
    /// The signature this call was made with, fully substituted.
    pub fn_type: &'a FnType,
    /// Values of the function's own generic arguments, lifetimes left out.
    pub params: &'a [ParameterValue],
    pub arguments: Vec<BuiltinFunctionArgument<'a>>,
    pub output_memory: &'a MemoryRef,
    pub call_span: &'a Span,
    pub context: &'a mut ExecutionContext<'b, 'c>,
}

impl<'a, 'b, 'c> BuiltinFunctionInput<'a, 'b, 'c> {
    pub fn ensure_arg_count(&self, generics: usize, args: usize) -> Result<()> {
        // Function call normally checks for argument count before the function's
        // implementation is called, so failing here is an internal error.
        ensure!(
            self.params.len() == generics,
            Error::new(
                ErrorId::InvalidNumberOfGenericArguments,
                self.call_span,
                format!(
                    "invalid number of generic arguments: expected {}, provided {}",
                    generics,
                    self.params.len()
                ),
                "wrong number of generic arguments",
                ErrorLevel::Detailed,
            )
        );
        ensure!(
            self.arguments.len() == args,
            Error::new(
                ErrorId::InvalidNumberOfArguments,
                self.call_span,
                format!(
                    "invalid number of arguments: expected {}, provided {}",
                    args,
                    self.arguments.len()
                ),
                "wrong number of arguments",
                ErrorLevel::Detailed,
            )
        );
        Ok(())
    }
}

pub type BuiltinFn =
    Arc<dyn Fn(BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> + Send + Sync>;

/// Replace the body of a `core`, `alloc` or `std` function with a native implementation.
///
/// Everything but the last segment of `path` is resolved as a module. A function declared
/// somewhere else (e.g. an `extern` block inside a function body) -- is reached through
/// [`override_fn_in_scope`] instead.
fn override_fn(
    context: &mut LoadContext,
    path: &str,
    f: impl Fn(BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> + Send + Sync + 'static,
) -> Result<()> {
    let mut syn_path =
        syn::parse_str::<syn::Path>(path).context(ErrorLevel::Detailed, "invalid built-in path")?;
    ensure!(
        syn_path.segments.len() >= 2,
        ErrorLevel::Detailed,
        "expected at least 2 path segments"
    );
    let package_id: &PackageId = match syn_path.segments[0].ident.to_string().as_str() {
        "core" => &CORE_PACKAGE_ID,
        "alloc" => &ALLOC_PACKAGE_ID,
        "std" => &STD_PACKAGE_ID,
        _ => bail!(ErrorLevel::Detailed, "invalid path"),
    };
    let last = syn_path
        .segments
        .pop()
        .context(ErrorLevel::Detailed, "empty path")?;
    syn_path.segments[0] = syn::PathSegment {
        ident: Ident::new("crate", Span::call_site()),
        arguments: syn::PathArguments::None,
    };
    let parent_scope_path = resolve_path_as_module(
        context.definitions().into(),
        &package_id.root_scope_path(),
        &syn_path,
        PathContext::Regular,
        ErrorLevel::Detailed,
    )?;
    override_fn_in_scope(context, &parent_scope_path, &last.ident, f)
}

/// Replace the body of the function declared as `ident` in `scope`.
///
/// The implementation's errors are handed the call span on the way out, so one built in
/// deep in `core` reports the user's call site rather than nothing. A detail that already
/// named a location keeps it -- see [`Error::or_span`].
fn override_fn_in_scope(
    context: &LoadContext,
    scope: &ScopePath,
    ident: &Ident,
    f: impl Fn(BuiltinFunctionInput<'_, '_, '_>) -> Result<MemoryRef> + Send + Sync + 'static,
) -> Result<()> {
    let f = move |input: BuiltinFunctionInput<'_, '_, '_>| {
        let call_span = input.call_span;
        f(input).or_err_span(call_span)
    };
    function_item(context, scope, ident)?.modify_definition(
        context.definitions(),
        ErrorLevel::Detailed,
        |fn_definition| {
            fn_definition.set_builtin(Some(Arc::new(f)));
            tracing::trace!(
                "successfully overriden function `{}`",
                fn_definition.fn_scope_path()
            );
            Ok(())
        },
    )
}

/// The item declaring the function named `ident` in `scope`.
fn function_item(context: &LoadContext, scope: &ScopePath, ident: &Ident) -> Result<FunctionItem> {
    context
        .packages
        .scope(scope)?
        .value_namespace
        .get(ident)
        .context(ErrorLevel::Detailed, "invalid fn path: item not found")?
        .kind
        .as_function()
        .context(ErrorLevel::Detailed, "invalid fn path: not a function")
        .cloned()
}

/// Trait impls the compiler generates rather than `core` declaring them.
///
/// `Pointee` is `#[rustc_deny_explicit_impl]`: `rustc` knows every type's metadata and writes
/// the impls itself, so there is nothing in the source to load. Only the slice one is here --
/// a thin pointer's `Metadata = ()` would need a blanket impl, which would then be ambiguous
/// with this one, and nothing asks for it yet.
const COMPILER_GENERATED_IMPLS: &str = "\
impl<T> crate::ptr::Pointee for [T] {
    type Metadata = usize;
}
impl<T> crate::ptr::Pointee for str {
    type Metadata = usize;
}
impl<T: crate::marker::Sized> crate::ptr::Pointee for T {
    type Metadata = ();
}
";

/// The `format_args!` expansion reaches `core::fmt::rt` by name, and `mod rt` is private.
///
/// `rustc` does not need a name for it: the module's items are lang items, and lowering
/// refers to them directly. Nothing here reads `#[lang = "..."]`, so [`expand_macro`] has to
/// write a path, and a path into a private module is what visibility exists to reject. The
/// re-export grants the expansion the access the compiler gives itself. The alias keeps it
/// out of the way of the private `rt` already in that namespace.
///
/// [`expand_macro`]: crate::macros::expand_macro
// TODO: refactor to avoid exposing the module to everything
const FMT_INTERNALS_REEXPORT: &str = "pub use crate::fmt::rt as rintr_rt;\n";

/// Register the impls `rustc` generates, into `core` where they belong, along with the
/// re-export and `core::__rintr` items that macro expansions refer to.
///
/// Called alongside [`override_builtins`], and for the same reason: a package restored from
/// the cache has not been through impl registration.
pub fn register_compiler_generated_impls(context: &mut LoadContext) -> Result<()> {
    context.load_str_from_source(
        &CORE_PACKAGE_ID.root_scope_path(),
        "rintr_generated.rs",
        COMPILER_GENERATED_IMPLS,
    )?;
    context.load_str_from_source(
        &ScopePath::parse_std_module_path("core::fmt")?,
        "rintr_fmt.rs",
        FMT_INTERNALS_REEXPORT,
    )?;
    register_rintr_module(context)
}

/// Insert overrides into existing function items in the context.
///
/// This causes the interpreter to call native functions internally,
/// rather than attempting to execute the source code of those functions.
///
/// This can be called multiple times to change the value of `overflow_checks`.
/// Each call will overwrite previous overrides with new ones.
///
/// As built-ins are not serializable, this function should also be called after
/// deserializing packages.
pub fn override_builtins(
    context: &mut LoadContext,
    overflow_checks: bool,
    ub_checks: bool,
) -> Result<()> {
    WELL_KNOWN.validate(context)?;
    override_operators(context, overflow_checks)?;
    override_intrinsics(context, overflow_checks, ub_checks)?;
    override_rintr_builtins(context)?;
    Ok(())
}

/// Create a package and scopes for [language prelude](https://doc.rust-lang.org/reference/names/preludes.html#language-prelude).
///
/// See also: [`LANGUAGE_PRELUDE_PACKAGE_ID`] docs.
pub fn register_language_prelude(context: &mut LoadContext) -> Result<()> {
    let package = Package::new(
        PackageConfig {
            package_id: LANGUAGE_PRELUDE_PACKAGE_ID.clone(),
            crate_name: Ident::new("_", Span::call_site()),
            overflow_checks: context.overflow_checks,
            test: false,
            borrow_check: false,
            dependencies: Default::default(),
        },
        None,
    )?;
    context.packages.add_package(Arc::new(package))?;
    let scope_path = ScopePath::new_package_root(LANGUAGE_PRELUDE_PACKAGE_ID.clone());
    let span = Span::call_site();
    for (name, type_) in [
        ("bool", Type::BOOL),
        ("char", Type::CHAR),
        ("i8", Type::I8),
        ("i16", Type::I16),
        ("i32", Type::I32),
        ("i64", Type::I64),
        ("i128", Type::I128),
        ("u8", Type::U8),
        ("u16", Type::U16),
        ("u32", Type::U32),
        ("u64", Type::U64),
        ("u128", Type::U128),
        ("isize", Type::ISIZE),
        ("usize", Type::USIZE),
        ("f32", Type::F32),
        ("f64", Type::F64),
        ("f128", Type::F128),
        ("f16", Type::F16),
        ("str", Type::Str),
    ] {
        context
            .packages
            .scope_mut(&scope_path)?
            .type_namespace
            .add(
                &Ident::new(name, Span::call_site()),
                TypeNamespaceItem {
                    kind: TypeNamespaceItemKind::PrimitiveType(type_),
                    visibility: Visibility::Public,
                },
            )?;
        context.packages.add_scope(
            &scope_path,
            ScopePathComponent::Type(Ident::new(name, span.clone())),
        )?;
    }

    Ok(())
}
