//! The borrow checker.
//!
//! It runs on a lowered [`Body`]. The body is a tree, so the first step is to flatten it
//! into a [control-flow graph](Cfg). The graph is turned into [facts] about loans, regions
//! and variables, and [Polonius](polonius_engine) works out from those where a loan is
//! still live at a point that does something the loan forbids.
//!
//! What is followed is references held in locals, in tuples and arrays, in structs, enums
//! and unions through their lifetime arguments, and in closures through what they capture;
//! through calls of declared functions; and out of the body through its own signature. A
//! value whose type has drop code keeps what it borrows until it is dropped. Everything
//! that is not modelled is left out in the direction that loses errors, never the one that
//! makes them up.
//!
//! Every place where something is left out goes through [`lenient`]. Set
//! `RINTR_BORROW_CHECK_STRICT=1` to make each of them an error, so that a body only passes
//! if all of it was checked, and `RINTR_BORROW_CHECK_COMPARE=1` to run two of Polonius's
//! algorithms and panic where they disagree.

mod adt;
mod cfg;
mod diagnostics;
mod drop;
mod facts;
mod normalize;
mod places;
mod regions;

pub use self::cfg::Cfg;

use {
    crate::{
        ErrorLevel, Result, ScopePath, bail,
        definitions::Knowns,
        error::unsupported_spanless,
        execution::Body,
        packages::Definitions,
        type_::{FnType, Region, Type},
        type_check::LocalId,
    },
    polonius_engine::{Algorithm, Output},
    proc_macro2::Span,
    std::{env, fmt::Display, sync::LazyLock},
};

fn is_set(variable: &str) -> bool {
    env::var_os(variable).is_some_and(|value| value == "1")
}

static STRICT: LazyLock<bool> = LazyLock::new(|| is_set("RINTR_BORROW_CHECK_STRICT"));
static COMPARE: LazyLock<bool> = LazyLock::new(|| is_set("RINTR_BORROW_CHECK_COMPARE"));

/// The checker does not model `what`, and goes on as if it was not there, which can only
/// lose an error. With `RINTR_BORROW_CHECK_STRICT=1` this is an error instead.
///
/// The error has no span: whoever knows where in the source this is adds it.
fn lenient(what: impl Display) -> Result<()> {
    if *STRICT {
        bail!(unsupported_spanless(
            format_args!("borrow check of {what}"),
            ErrorLevel::Detailed
        ));
    }
    tracing::debug!("borrow check left out {what}");
    Ok(())
}

/// What the source says a body is, as far as lifetimes go.
#[derive(Debug, Clone, Copy)]
pub enum Declared<'a> {
    /// A declared function, with its signature: its lifetimes are the ones the body
    /// cannot choose.
    Function(&'a FnType),
    /// The value of a const or a static, which borrows nothing that ever goes away.
    Const,
    /// Nothing is written down: a closure, or a body that was generated.
    Nothing,
}

/// A lifetime that the body of a closure cannot choose, as whoever calls the closure
/// finds it again.
///
/// The body is checked knowing nothing of how these relate. What it turns out to need --
/// that everything borrowed for one of them is borrowed for another as well -- is kept
/// with the lowered body, for the caller to hold to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ClosureRegion {
    /// A lifetime in the type of the closure itself, counted in the order they come in
    /// that type: the lifetimes of what it captures, and of what it returns.
    Captured(usize),
    /// The lifetime of the `&self` or `&mut self` the closure is called through.
    Receiver,
    /// A lifetime in the types of the arguments, counted over all of them in order.
    Argument(usize),
    /// A lifetime in the type of the result of one call, counted in order.
    Returned(usize),
    /// `'static`, or a lifetime that is declared around the closure.
    Named(Region),
}

/// A type written in the body, where it names a lifetime: in a `let`, after an `as`, for
/// an argument of a closure.
#[derive(Debug, Clone)]
pub struct Ascription {
    /// The local that holds the value the type is written for. `None` if the value is in
    /// a place that has a type of its own already.
    pub local: Option<LocalId>,
    pub type_: Type,
    pub span: Span,
}

/// Check the borrows of a lowered body, which was declared at `scope_path` under the bounds
/// `knowns`. `ascriptions` are the types written in it for its locals, whose lifetimes
/// lowering does not keep.
///
/// Returns what the body needs of the lifetimes its caller chooses, if it is the body of
/// a closure: see [`ClosureRegion`].
///
/// Nothing is checked if the package the body is declared in has
/// [`borrow_check`](crate::PackageConfig::borrow_check) turned off.
pub fn check_body(
    body: &Body,
    scope_path: &ScopePath,
    knowns: &Knowns,
    declared: Declared<'_>,
    ascriptions: &[Ascription],
    definitions: Definitions<'_>,
) -> Result<Vec<(ClosureRegion, ClosureRegion)>> {
    let config = definitions.package_config(scope_path.package_id())?;
    if !config.borrow_check {
        return Ok(Vec::new());
    }
    let cfg = match Cfg::build(body) {
        Ok(cfg) => cfg,
        Err(error) => {
            if *STRICT {
                return Err(error);
            }
            tracing::debug!("borrow check of `{scope_path}` skipped: {error}");
            return Ok(Vec::new());
        }
    };
    let input = facts::Input {
        body,
        scope_path,
        knowns,
        declared,
        ascriptions,
    };
    let facts = facts::collect(&cfg, input, definitions)?;
    // Nothing is borrowed, and there are no two lifetimes that could be taken for one
    // another: nothing can go wrong.
    if facts.loans.is_empty() && facts.universal.len() < 2 {
        return Ok(Vec::new());
    }
    let algorithm = if *COMPARE {
        Algorithm::Compare
    } else {
        Algorithm::Hybrid
    };
    let output = Output::compute(&facts.facts, algorithm, false);
    // What the body of a closure needs of the lifetimes its caller chooses is for the
    // caller to see to, and is no error here.
    let mut requirements = Vec::new();
    let mut is_failed = !output.errors.is_empty();
    for (longer, shorter) in output.subset_errors.values().flatten() {
        match facts.requirement(*longer, *shorter) {
            Some(requirement) => {
                if !requirements.contains(&requirement) {
                    requirements.push(requirement);
                }
            }
            None => is_failed = true,
        }
    }
    if is_failed {
        diagnostics::report(&cfg, body, &facts)?;
    }
    Ok(requirements)
}
