use {
    crate::{Interpreter, Result, context::InterpreterContext},
    std::{path::PathBuf, sync::mpsc},
};

#[derive(Debug)]
pub(crate) struct InterpreterConfig {
    pub(crate) capture_stdout: bool,
    pub(crate) overflow_checks: bool,
    pub(crate) ub_checks: bool,
    pub(crate) cache_dir: Option<PathBuf>,
    pub(crate) enable_cache: bool,
    pub(crate) stdout_sender: Option<mpsc::SyncSender<Vec<u8>>>,
}

impl Default for InterpreterConfig {
    fn default() -> Self {
        Self {
            capture_stdout: false,
            // Currently, `overflow_checks` and `ub_checks` are cheap enough
            // to always enable them. If they become too costly, we may set
            // the default value to `cfg!(debug_assertions)`.
            overflow_checks: true,
            ub_checks: true,
            cache_dir: None,
            enable_cache: true,
            stdout_sender: None,
        }
    }
}

#[derive(Debug, Default)]
pub struct InterpreterBuilder {
    config: InterpreterConfig,
}

impl InterpreterBuilder {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn capture_stdout(mut self, value: bool) -> Self {
        self.config.capture_stdout = value;
        self
    }
    pub fn overflow_checks(mut self, value: bool) -> Self {
        self.config.overflow_checks = value;
        self
    }
    /// Run `core`'s UB precondition checks, as a debug build of the same code would.
    pub fn ub_checks(mut self, value: bool) -> Self {
        self.config.ub_checks = value;
        self
    }
    pub fn cache_dir(mut self, value: Option<PathBuf>) -> Self {
        self.config.cache_dir = value;
        self
    }
    pub fn set_cache_enabled(mut self, value: bool) -> Self {
        self.config.enable_cache = value;
        self
    }
    pub fn build(self) -> Result<Interpreter> {
        Ok(Interpreter {
            context: InterpreterContext::new(self.config)?,
        })
    }
}
