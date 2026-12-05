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
//! Set `RINTR_BORROW_CHECK_STRICT=1` to fail on a body the checker cannot model at all,
//! rather than leave it unchecked, and `RINTR_BORROW_CHECK_COMPARE=1` to run two of
//! Polonius's algorithms and panic where they disagree.

mod adt;
mod cfg;
mod diagnostics;
mod facts;
mod places;
mod regions;

pub use self::cfg::Cfg;

use {
    crate::{
        ErrorLevel, Result, ScopePath, bail, definitions::Knowns, execution::Body,
        packages::Definitions, type_::FnType,
    },
    polonius_engine::{Algorithm, Output},
    std::{env, sync::LazyLock},
};

/// Something the borrow checker does not model.
///
/// A body it cannot model is left unchecked rather than checked wrongly.
#[derive(Debug)]
pub struct Unsupported(pub String);

fn is_set(variable: &str) -> bool {
    env::var_os(variable).is_some_and(|value| value == "1")
}

static STRICT: LazyLock<bool> = LazyLock::new(|| is_set("RINTR_BORROW_CHECK_STRICT"));
static COMPARE: LazyLock<bool> = LazyLock::new(|| is_set("RINTR_BORROW_CHECK_COMPARE"));

/// Check the borrows of a lowered body, which was declared at `scope_path` under the bounds
/// `knowns`. `signature` is what the function is declared as, if the body is a declared
/// function's: its lifetimes are the ones the body cannot choose.
///
/// Nothing is checked if the package the body is declared in has
/// [`borrow_check`](crate::PackageConfig::borrow_check) turned off.
pub fn check_body(
    body: &Body,
    scope_path: &ScopePath,
    knowns: &Knowns,
    signature: Option<&FnType>,
    definitions: Definitions<'_>,
) -> Result<()> {
    let config = definitions.package_config(scope_path.package_id())?;
    if !config.borrow_check {
        return Ok(());
    }
    let cfg = match Cfg::build(body) {
        Ok(cfg) => cfg,
        Err(Unsupported(reason)) => {
            if *STRICT {
                bail!(
                    ErrorLevel::Detailed,
                    "borrow checker does not support `{scope_path}`: {reason}"
                );
            }
            tracing::debug!("borrow check of `{scope_path}` skipped: {reason}");
            return Ok(());
        }
    };
    let facts = facts::collect(&cfg, body, knowns, signature, definitions)?;
    // Nothing is borrowed, so nothing can go wrong.
    if facts.loans.is_empty() {
        return Ok(());
    }
    let algorithm = if *COMPARE {
        Algorithm::Compare
    } else {
        Algorithm::Hybrid
    };
    let output = Output::compute(&facts.facts, algorithm, false);
    if output.errors.is_empty() {
        return Ok(());
    }
    diagnostics::report(&cfg, body, &facts)
}
