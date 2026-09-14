use {
    anyhow::bail,
    fs_err::PathExt,
    regex::Regex,
    std::{
        env,
        path::{Path, PathBuf},
        process::Command,
    },
};

fn unnightly(code: &str) -> String {
    let code = code.replace(" is !null", "");
    let regex = Regex::new(r" is ((const ([\w_\-]+|'\\u\{\w+\}')){0,1}\.\.={0,1}(const ([\w_\-]+|'\\u\{\w+\}')){0,1}( \| ){0,1})*").expect("invalid regex");

    let regex2 = Regex::new(r"\sconst impl").expect("invalid regex");

    // `impl<..> const Trait for X` is `impl<..> Trait for X`. The `const` sits after the
    // generic parameter list, so `impl const` never sees it, and the `const N: usize` of a
    // const generic must survive -- hence the anchor on the closing `>` of the list. The
    // match is stopped by `{`, `}` and `;` so it cannot wander out of an impl header, and
    // the whitespace around `const` is preserved so that line numbers in `core` do not
    // shift.
    let impl_const = Regex::new(r"(?s)(\bimpl\b[^{};]*?>)(\s*)const[ \t]+").expect("invalid regex");

    // `[const] Trait` is `Trait`, plus a promise about const contexts that means nothing
    // here. It has to go rather than stay: `syn` parses it as a verbatim bound, which the
    // bound parser drops -- so `trait DerefMut: [const] Deref` would lose its supertrait,
    // and with it `Self::Target`. Only spaces and tabs after the token are taken with it,
    // never a newline: a bound long enough to wrap puts the newline right there, and
    // swallowing it would shift every line number in `core` after this point.
    let bracket_const = Regex::new(r"\[const\][ \t]*").expect("invalid regex");

    let code = regex.replace_all(&code, "");
    let code = regex2.replace_all(&code, " impl");
    let code = impl_const.replace_all(&code, "${1}${2}");
    let code = bracket_const.replace_all(&code, "");
    code.replace("const trait", "trait")
        .replace("const unsafe trait", "unsafe trait")
        .replace(" + const ", " + ")
        .replace("impl const", "impl")
        .replace("is !null", "")
}

// Tests are not supported in build scripts, so we'll just call it from `main`.
fn test_unnightly() {
    assert_eq!(
        unnightly("pub struct Nanoseconds(u32 is const 0..=const 999_999_999);"),
        "pub struct Nanoseconds(u32);"
    );
    assert_eq!(
        unnightly("pub struct NonZeroU8Inner(u8 is const 1..);"),
        "pub struct NonZeroU8Inner(u8);"
    );
    assert_eq!(
        unnightly("pub struct NonZeroI8Inner(i8 is ..const 0 | const 1..);"),
        "pub struct NonZeroI8Inner(i8);"
    );
    assert_eq!(
        unnightly("pub struct UsizeNoHighBit(usize is const 0..=const HALF_USIZE);"),
        "pub struct UsizeNoHighBit(usize);"
    );
    assert_eq!(
        unnightly("pub struct I32NotAllOnes(i32 is ..const -1 | const 0..);"),
        "pub struct I32NotAllOnes(i32);"
    );
    assert_eq!(
        unnightly(r"pub struct NonZeroCharInner(char is const '\u{1}'..=const '\u{10ffff}');"),
        "pub struct NonZeroCharInner(char);"
    );
    assert_eq!(
        unnightly(r"pub const unsafe trait TrivialClone: [const] Clone { }"),
        "pub unsafe trait TrivialClone: Clone { }"
    );
    assert_eq!(
        unnightly("\nconst impl<I: [const] Clone> Cycle<I> {"),
        " impl<I: Clone> Cycle<I> {"
    );
    assert_eq!(
        unnightly(r"impl<T: PointeeSized, U: PointeeSized> CoerceUnsized<*const U is !null>"),
        "impl<T: PointeeSized, U: PointeeSized> CoerceUnsized<*const U>"
    );
    // `const` after the generic parameter list of an `impl`, in the three shapes `core`
    // writes it in. The `const N : usize` of a const generic must survive all of them.
    assert_eq!(
        unnightly("unsafe impl<T> const SliceIndex<[T]> for usize {"),
        "unsafe impl<T> SliceIndex<[T]> for usize {"
    );
    assert_eq!(
        unnightly("impl<T, const N : usize> const Copy for [T; N] {"),
        "impl<T, const N : usize> Copy for [T; N] {"
    );
    assert_eq!(
        unnightly("impl<T, const N : usize> Copy for [T; N] {"),
        "impl<T, const N : usize> Copy for [T; N] {"
    );
    // A header long enough to wrap keeps its line breaks, so that spans reported against
    // `core` still point at the right line. Written with escapes rather than as a block
    // string because the space `[const]` leaves behind at a line end is significant.
    assert_eq!(
        unnightly(
            "impl<T, I, const N : usize> const Index<I> for [T; N] where [T]: [const]\n    Index<I> {"
        ),
        "impl<T, I, const N : usize> Index<I> for [T; N] where [T]: \n    Index<I> {"
    );
    assert_eq!(
        unnightly("impl<T, I>\n    const ops::Index<I> for [T] where I: [const] SliceIndex<[T]> {"),
        "impl<T, I>\n    ops::Index<I> for [T] where I: SliceIndex<[T]> {"
    );
    assert_eq!(
        unnightly(
            r"pub(crate) unsafe trait SimdElement: Copy + const PartialEq +
    crate::fmt::Debug {
}
"
        ),
        "pub(crate) unsafe trait SimdElement: Copy + PartialEq +
    crate::fmt::Debug {
}
"
    );
}

fn process_lib(src_dir: &Path, lib_name: &str, output_dir: &Path) -> anyhow::Result<()> {
    let lib_path = src_dir.join(lib_name);
    let rustc_output = Command::new("rustc")
        .args(["--edition=2024", "-Zunpretty=expanded", "src/lib.rs"])
        .current_dir(lib_path)
        .env("RUSTC_BOOTSTRAP", "1")
        .output()?
        .stdout;

    let expanded_source = String::from_utf8(rustc_output)?;
    fs_err::write(
        output_dir.join(format!("{lib_name}_expanded_orig.rs")),
        &expanded_source,
    )?;

    let expanded_source = unnightly(&expanded_source);
    fs_err::write(
        output_dir.join(format!("{lib_name}_expanded.rs")),
        &expanded_source,
    )?;

    Ok(())
}

fn main() -> anyhow::Result<()> {
    test_unnightly();
    let sysroot = Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()?
        .stdout;
    let sysroot = PathBuf::from(String::from_utf8(sysroot)?.trim());
    let src_dir = sysroot.join("lib/rustlib/src/rust/library");
    let output_dir = PathBuf::from(env::var("OUT_DIR")?);
    if !src_dir.fs_err_try_exists()? {
        bail!(
            "Rust standard library files not found at {}",
            src_dir.display()
        );
    }
    process_lib(&src_dir, "core", &output_dir)?;
    process_lib(&src_dir, "alloc", &output_dir)?;
    process_lib(&src_dir, "std", &output_dir)?;

    // let serialized_source_map = postcard::to_stdvec(&proc_macro2::fallback::SourceMap::get())?;
    // fs_err::write(
    //     output_dir.join("source_map.postcard"),
    //     &serialized_source_map,
    // )?;
    Ok(())
}
