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
//! It replaces the fixpoint loop in [`resolver`](super::resolver), which is still there
//! for comparison. The tree is still built by the code the loop used, and some of its
//! helpers are still called from here: what speaks of "legacy" state exists for them.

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

/// Whether the `RINTR_CHECKER` environment variable asks for the fixpoint loop, which is
/// kept for comparison until it is deleted.
pub fn uses_fixpoint_loop() -> bool {
    static OLD: OnceLock<bool> = OnceLock::new();
    *OLD.get_or_init(|| std::env::var("RINTR_CHECKER").as_deref() == Ok("old"))
}

/// Analyse a body: infer every type in it and bind every call.
pub fn check_function_or_const(
    definitions: Definitions<'_>,
    input: &AnalysisInput,
) -> Result<FunctionOrConstBody> {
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
    checker.report_error(result);
    checker.finish(tree)
}
