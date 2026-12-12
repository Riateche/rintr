use {
    anyhow::bail,
    fs_err::PathExt,
    std::{
        env,
        path::{Path, PathBuf},
        process::Command,
    },
};

/// Expand a library for `target`: the interpreted program sees the same `cfg`s (pointer width
/// included) as the interpreter that runs it.
fn process_lib(
    src_dir: &Path,
    lib_name: &str,
    target: &str,
    output_dir: &Path,
) -> anyhow::Result<()> {
    let lib_path = src_dir.join(lib_name);
    let rustc_output = Command::new("rustc")
        .args(["--edition=2024", "-Zunpretty=expanded", "--target", target])
        .arg("src/lib.rs")
        .current_dir(lib_path)
        .env("RUSTC_BOOTSTRAP", "1")
        .output()?;
    // The exit status is no use here: `alloc` and `std` are expanded in full and then rejected
    // by a later stage for having no global allocator.
    if rustc_output.stdout.is_empty() {
        bail!(
            "failed to expand {lib_name} for {target}: {}",
            String::from_utf8_lossy(&rustc_output.stderr)
        );
    }

    let expanded_source = String::from_utf8(rustc_output.stdout)?;
    fs_err::write(
        output_dir.join(format!("{lib_name}_expanded.rs")),
        &expanded_source,
    )?;

    Ok(())
}

fn main() -> anyhow::Result<()> {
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
    let target = env::var("TARGET")?;
    process_lib(&src_dir, "core", &target, &output_dir)?;
    process_lib(&src_dir, "alloc", &target, &output_dir)?;
    process_lib(&src_dir, "std", &target, &output_dir)?;

    // let serialized_source_map = postcard::to_stdvec(&proc_macro2::fallback::SourceMap::get())?;
    // fs_err::write(
    //     output_dir.join("source_map.postcard"),
    //     &serialized_source_map,
    // )?;
    Ok(())
}
