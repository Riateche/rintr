use {
    anyhow::bail,
    fs_err::PathExt,
    std::{
        env,
        path::{Path, PathBuf},
        process::Command,
    },
};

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
