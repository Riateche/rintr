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
//! The tree it checks is built first, by the `new` function of each kind of node, with an
//! [`AnalysisContext`](super::context::AnalysisContext). Some helpers that build nodes or
//! look items up take that context too, and [`Checker::analysis`] is what hands it to them.

mod coerce;
mod context;
mod expectation;
mod finish;
mod mutability;
mod unsafety;

pub use self::{
    coerce::CoercionSite,
    context::{
        Because, BreakScope, Checker, ClosureSignature, DeferredCast, OperatorUse, display,
        display_type,
    },
    expectation::Expectation,
};

use {
    self::context::AnalysisState,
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
};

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
        AnalysisState::new(),
    );

    // Building the tree already puts a variable wherever a type is not written out. The table hands those variables out, so it knows
    // all of them.
    let frame_kind = match &input.syn_repr {
        SynFnOrConst::Fn(_) => BindingFrameKind::Function,
        SynFnOrConst::Const(_) => BindingFrameKind::Const,
    };
    checker
        .analysis
        .binding_frames
        .push_frame(frame_kind, input.scope_path.clone());
    let mut tree = build_body(input, &mut checker.analysis())?;
    checker.analysis.binding_frames.pop_frame()?;

    let result = checker.check_body(&mut tree);
    checker.report_error(result);
    checker.finish(tree)
}
