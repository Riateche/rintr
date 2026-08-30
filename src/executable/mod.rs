//! The representation execution runs on.
//!
//! Analysis produces a tree that is still shaped like its own input: the same
//! [`Expression`](crate::analysis) nodes it started from, mutated in place until they happen
//! to be resolved. Nothing in that type says analysis finished, so execution is full of
//! "this should have been resolved" guards.
//!
//! This module is what analysis is lowered *to*. The narrowing is the point:
//!
//! * No inference variables. [`Body::new`] rejects them, so `Type::Unknown`, `Type::Infer`
//!   and the unknown numeric types cannot appear. Generic parameters still can -- a generic
//!   body is fully analysed while mentioning its own parameters, which are substituted per
//!   call site.
//! * No unresolved sugar. Method calls, indexing, arithmetic and comparison operators must
//!   have been promoted to calls during analysis; there is nothing here to represent them.
//!   Field access became a [`Projection`], so it has no "which kind of field?" question left.
//! * No sub-expressions in eagerly evaluated position. Every operand is a [`Place`].
//!   Conditionally evaluated positions -- `if` branches, the right side of `&&`, match arm
//!   bodies -- stay nested, because lifting them would evaluate what should have been skipped.
//! * Every value has a destination. [`Statement::Assign`] names it; nothing depends on a
//!   separate pass stamping byte ranges onto nodes.
//! * Drops are explicit [`Statement::Drop`]s rather than an implicit epilogue.

// Nothing constructs these yet -- the lowering pass that does is the next stage. Remove this
// once `lower()` exists and execution runs on `Body`.
#![allow(dead_code)]

mod format;
mod place;
mod rvalue;
mod statement;

pub use self::{
    format::BodyDisplay,
    place::{Place, Projection},
    rvalue::{AggregateKind, LogicalOp, Rvalue},
    statement::{Arm, Guard, Statement},
};

use {
    crate::{
        analysis::LocalBindingIdent,
        bail,
        error::{ErrorLevel, Result},
        type_::Type,
    },
    indexmap::IndexMap,
    serde::{Deserialize, Serialize},
    syn::Ident,
};

/// Identifies a local within one [`Body`].
///
/// Compared by pointer identity, so shadowed bindings and generated temporaries never
/// collide, and -- unlike a byte range -- it survives substitution unchanged. That is what
/// lets a place mean the same thing in the generic body and in every instantiation of it.
pub type LocalId = LocalBindingIdent;

/// A lowered function or const body.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Body {
    name: Ident,
    locals: IndexMap<LocalId, Type>,
    arguments: Vec<LocalId>,
    return_place: LocalId,
    block: Block,
}

impl Body {
    /// Build a body, checking the invariants that cannot be expressed in the types.
    pub fn new(
        name: Ident,
        locals: IndexMap<LocalId, Type>,
        arguments: Vec<LocalId>,
        return_place: LocalId,
        block: Block,
    ) -> Result<Self> {
        for (local, type_) in &locals {
            if type_.has_inference_variables() {
                bail!(
                    ErrorLevel::Detailed,
                    "`{}` still has an inference variable in its type `{}` \
                     after analysis finished",
                    local.ident(),
                    type_
                );
            }
        }
        for local in arguments.iter().chain([&return_place]) {
            if !locals.contains_key(local) {
                bail!(
                    ErrorLevel::Detailed,
                    "`{}` is not among the body's locals",
                    local.ident()
                );
            }
        }
        // Locals are compared by identity, not by name, so a place built from a
        // same-named-but-different local is a silent bug without this check.
        let mut unknown = None;
        block.for_each_place(&mut |place| {
            if unknown.is_none() && !locals.contains_key(&place.local) {
                unknown = Some(place.local.clone());
            }
        });
        if let Some(local) = unknown {
            bail!(
                ErrorLevel::Detailed,
                "`{}` is used in the body but is not among its locals",
                local.ident()
            );
        }
        Ok(Self {
            name,
            locals,
            arguments,
            return_place,
            block,
        })
    }

    pub fn name(&self) -> &Ident {
        &self.name
    }

    pub fn locals(&self) -> &IndexMap<LocalId, Type> {
        &self.locals
    }

    pub fn arguments(&self) -> &[LocalId] {
        &self.arguments
    }

    /// Where the body's result goes. The caller supplies the memory for it.
    pub fn return_place(&self) -> &LocalId {
        &self.return_place
    }

    pub fn block(&self) -> &Block {
        &self.block
    }

    pub fn local_type(&self, local: &LocalId) -> Option<&Type> {
        self.locals.get(local)
    }

    /// Render as Rust-like source. For debugging and for snapshot tests.
    pub fn display(&self) -> BodyDisplay<'_> {
        BodyDisplay::new(self)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Block {
    pub statements: Vec<Statement>,
}

impl Block {
    pub fn new(statements: Vec<Statement>) -> Self {
        Self { statements }
    }

    /// Visit every place mentioned anywhere in this block, including nested blocks.
    pub fn for_each_place(&self, f: &mut impl FnMut(&Place)) {
        for statement in &self.statements {
            statement.for_each_place(f);
        }
    }
}
