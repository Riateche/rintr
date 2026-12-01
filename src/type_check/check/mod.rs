//! The single-pass type checker.
//!
//! It checks a body once, in evaluation order: each expression is checked against the type
//! its surroundings expect, types are unified in one inference table, and trait bounds
//! wait as obligations until the types they mention are known.
//!
//! The rules for each kind of expression and pattern are next to the kinds themselves, in
//! `expression/check.rs` and `pattern/check.rs`. What they share is here: the state of
//! the check ([`Checker`]), what is expected of an expression ([`Expectation`]), coercions,
//! and what happens once the whole body has been seen.
//!
//! It is replacing the fixpoint loop in [`resolver`](super::resolver) one construct at a
//! time. Everything here that speaks of modes, of constructs not migrated yet and of the
//! helpers of the loop is scaffolding for that transition and goes away with the loop.

mod coerce;
mod context;
mod expectation;
mod finish;

pub use self::{
    coerce::CoercionSite,
    context::{BreakScope, Checker, ClosureSignature, DeferredCast, display, display_type},
    expectation::Expectation,
};

use {
    self::context::LegacyState,
    crate::{
        Result,
        infer::InferTable,
        packages::Definitions,
        type_check::{
            BindingFrameKind,
            resolver::{
                AnalysisInput, FunctionOrConstBody, SynFnOrConst, all_params, build_body,
                ensure_not_instantiated,
            },
        },
    },
    indexmap::IndexMap,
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

/// Say on stderr which checker analysed a body, and what made the single-pass checker
/// give up on it if it did. This is how the constructs still to be migrated are counted:
/// set the `RINTR_CHECKER_STATS` environment variable and tally the lines.
fn record_outcome(outcome: Option<&'static str>) {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    if *ENABLED.get_or_init(|| std::env::var_os("RINTR_CHECKER_STATS").is_some()) {
        match outcome {
            None => eprintln!("checker: checked"),
            Some(construct) => eprintln!("checker: fallback: {construct}"),
        }
    }
}

/// Analyse a body with the single-pass checker.
///
/// The outer error is a genuine error in the analysed code. The inner one only says that
/// this checker cannot analyse the body yet.
pub fn check_function_or_const(
    definitions: Definitions<'_>,
    input: &AnalysisInput,
) -> Result<Result<FunctionOrConstBody, NotYetMigrated>> {
    let result = check(definitions, input)?;
    record_outcome(result.as_ref().err().copied());
    Ok(result.map_err(NotYetMigrated))
}

fn check(
    definitions: Definitions<'_>,
    input: &AnalysisInput,
) -> Result<Result<FunctionOrConstBody, &'static str>> {
    ensure_not_instantiated(input)?;
    let all_params = all_params(input);
    let mut checker = Checker::new(
        definitions,
        input,
        &all_params,
        InferTable::new(),
        IndexMap::new(),
        LegacyState::new(),
    );

    // The tree is built the way the fixpoint loop builds it, which already puts a variable
    // wherever a type is not written out. The table hands those variables out, so it knows
    // all of them.
    let frame_kind = match &input.syn_repr {
        SynFnOrConst::Fn(_) => BindingFrameKind::Function,
        SynFnOrConst::Const(_) => BindingFrameKind::Const,
    };
    checker
        .legacy
        .binding_frames
        .push_frame(frame_kind, input.scope_path.clone());
    let mut tree = build_body(input, &mut checker.legacy())?;
    checker.legacy.binding_frames.pop_frame()?;

    let result = checker.check_body(&mut tree);
    if let Some(construct) = checker.gave_up_on() {
        return Ok(Err(construct));
    }
    if let Err(error) = result {
        checker.report(error);
    }
    let result = checker.finish(tree);
    if let Some(construct) = checker.gave_up_on() {
        return Ok(Err(construct));
    }
    result
}
