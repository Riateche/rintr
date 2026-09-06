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

mod execute;
mod format;
mod place;
mod rvalue;
mod statement;

pub use self::{
    format::BodyDisplay,
    place::{Operand, Place, Projection},
    rvalue::{AggregateKind, Callee, Rvalue},
    statement::{Arm, Guard, Statement},
};

use {
    crate::{
        bail,
        definitions::Bounds,
        error::{ErrorLevel, Result},
        scopes::Definitions,
        type_::Type,
        type_check::LocalId,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::ops::Range,
    syn::Ident,
};

/// A lowered function or const body.
#[derive(Debug, Clone)]
pub struct Body {
    name: Ident,
    locals: IndexMap<LocalId, Type>,
    arguments: Vec<LocalId>,
    return_place: LocalId,
    block: Block,
    bounds: Bounds,
}

impl Body {
    /// Build a body, checking the invariants that cannot be expressed in the types.
    pub fn new(
        name: Ident,
        locals: IndexMap<LocalId, Type>,
        arguments: Vec<LocalId>,
        return_place: LocalId,
        block: Block,
        bounds: Bounds,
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
            bounds,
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

    pub fn bounds(&self) -> &Bounds {
        &self.bounds
    }
}

#[derive(Debug, Clone, Default)]
pub struct Block {
    pub statements: Vec<Statement>,
    pub temporaries: Vec<LocalId>,
}

impl Block {
    // TODO: pass real own_bindings
    pub fn new(statements: Vec<Statement>, temporaries: Vec<LocalId>) -> Self {
        Self {
            statements,
            temporaries,
        }
    }

    /// Visit every place mentioned anywhere in this block, including nested blocks.
    pub fn for_each_place(&self, f: &mut impl FnMut(&Place)) {
        for statement in &self.statements {
            statement.for_each_place(f);
        }
    }
}

/// Where each local lives in a call frame.
///
/// Computed from `locals` alone -- there is nothing else to lay out, because every value in
/// the body has a local to live in. That is what retires the tree walk `populate_stack_space`
/// had to do, and why the layout no longer has to be recomputed after substitution for any
/// reason other than the types changing size.
#[derive(Debug, Clone)]
pub struct FrameLayout {
    pub locals: IndexMap<LocalId, Range<usize>>,
    pub size: usize,
}

// Memory reserved in each call frame for storing `&self`
// argument for drop calls.
pub const DROP_ARG_MEMORY: Range<usize> = 0..size_of::<usize>();

impl Body {
    /// Lay the locals out end to end, in declaration order.
    pub fn frame_layout(&self, context: Definitions<'_>, span: &Span) -> Result<FrameLayout> {
        let mut offset = DROP_ARG_MEMORY.end;
        let mut locals = IndexMap::new();
        for (local, type_) in &self.locals {
            let size = type_.byte_size(context, span)?;
            locals.insert(local.clone(), offset..offset + size);
            offset += size;
        }
        Ok(FrameLayout {
            locals,
            size: offset,
        })
    }

    /// Instantiate this body's generic parameters.
    ///
    /// Only three things mention a type: the `locals` map, the definitions an rvalue names,
    /// and the patterns. Places do not -- a place is a `LocalId` and a list of positions --
    /// which is what makes this a fraction of the size of the analysed IR's version.
    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        if mapping.is_empty() {
            return Ok(self.clone());
        }
        let mut locals = IndexMap::with_capacity(self.locals.len());
        for (local, type_) in &self.locals {
            locals.insert(
                local.clone(),
                type_.substitute_params(context, span, mapping, error_level)?,
            );
        }
        Ok(Self {
            name: self.name.clone(),
            locals,
            arguments: self.arguments.clone(),
            return_place: self.return_place.clone(),
            block: self
                .block
                .substitute_params(context, span, mapping, error_level)?,
            bounds: self
                .bounds
                .substitute_params(mapping, None, context, span, error_level)?,
        })
    }
}

impl Block {
    fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            statements: self
                .statements
                .iter()
                .map(|statement| statement.substitute_params(context, span, mapping, error_level))
                .collect::<Result<_>>()?,
            temporaries: self.temporaries.clone(),
        })
    }
}
