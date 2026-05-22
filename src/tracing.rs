use {
    std::{env, sync::Once},
    tracing::level_filters::LevelFilter,
    tracing_subscriber::EnvFilter,
};

pub fn init_for_test() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if env::args().any(|arg| arg == "--nocapture" || arg == "--show-output") {
            tracing_subscriber::fmt()
                .with_env_filter(
                    EnvFilter::builder()
                        .with_default_directive(LevelFilter::INFO.into())
                        .from_env()
                        .expect("invalid RUST_LOG env var"),
                )
                .init();
        }
    });
}
