use {
    std::{env, sync::Once},
    tracing_subscriber::EnvFilter,
};

/// What gets logged: `info` and above unless `RUST_LOG` says otherwise.
///
/// Polonius logs how long each run of the borrow checker took at `info`, once per function,
/// so it starts at `warn`. `RUST_LOG` can still turn it up.
pub fn env_filter() -> EnvFilter {
    let mut directives = "info,polonius_engine=warn".to_owned();
    if let Ok(from_env) = env::var(EnvFilter::DEFAULT_ENV) {
        directives = format!("{directives},{from_env}");
    }
    EnvFilter::builder()
        .parse(directives)
        .expect("invalid RUST_LOG env var")
}

pub fn init_for_test() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if env::args().any(|arg| arg == "--nocapture" || arg == "--show-output") {
            tracing_subscriber::fmt()
                .with_env_filter(env_filter())
                .init();
        }
    });
}
