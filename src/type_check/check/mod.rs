//! The single-pass type checker.
//!
//! It checks a body once, in evaluation order: each expression is checked against the type
//! its surroundings expect, types are unified in one inference table, and trait bounds
//! wait as obligations until the types they mention are known.
//!
//! It is replacing the fixpoint loop in [`resolver`](super::resolver) one construct at a
//! time. Everything in this file that speaks of modes and of constructs not migrated yet
//! is scaffolding for that transition and goes away with the loop.

use {
    crate::{
        Result,
        packages::Definitions,
        type_check::resolver::{AnalysisInput, FunctionOrConstBody},
    },
    std::sync::OnceLock,
};

/// Which implementation analyses a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckerMode {
    /// Only the fixpoint loop.
    Old,
    /// The single-pass checker, with the fixpoint loop taking over any body that contains a
    /// construct the checker does not handle yet.
    NewWithFallback,
    /// Only the single-pass checker: a construct it does not handle yet is an error.
    NewOnly,
}

/// The mode selected by the `RINTR_CHECKER` environment variable: `old`, `new` or
/// `fallback`. Without it, the mode is [`CheckerMode::NewWithFallback`].
pub fn checker_mode() -> CheckerMode {
    static MODE: OnceLock<CheckerMode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("RINTR_CHECKER").as_deref() {
        Ok("old") => CheckerMode::Old,
        Ok("new") => CheckerMode::NewOnly,
        _ => CheckerMode::NewWithFallback,
    })
}

/// The body contains a construct the single-pass checker does not handle yet. Carries a
/// description of that construct.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotYetMigrated(pub &'static str);

/// Analyse a body with the single-pass checker.
///
/// The outer error is a genuine error in the analysed code. The inner one only says that
/// this checker cannot analyse the body yet.
pub fn check_function_or_const(
    _definitions: Definitions<'_>,
    _input: &AnalysisInput,
) -> Result<Result<FunctionOrConstBody, NotYetMigrated>> {
    Ok(Err(NotYetMigrated("function and const bodies")))
}
