use {rintr::Interpreter, tracing::level_filters::LevelFilter, tracing_subscriber::EnvFilter};

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env()
                .expect("invalid RUST_LOG env var"),
        )
        .init();

    let mut interpreter = Interpreter::new();

    let scope = interpreter.default_scope_path().clone();
    interpreter.load_source(
        &scope,
        Some("main.rs"),
        r#"
            use core::num::FpCategory;

            fn main() {
                let a = FpCategory::Zero;
                println!("{}", a);
            }
            "#,
    )?;
    interpreter.execute_entry_point()?;
    // TODO: load file
    Ok(())
}
