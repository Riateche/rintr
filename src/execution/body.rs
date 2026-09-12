use {
    crate::{
        ErrorLevel, Result, bail,
        definitions::{Bounds, ParamMapping},
        error::WithErrSpan,
        execution::{Block, FrameLayout, format::BodyDisplay, frame_layout::DROP_ARG_MEMORY},
        packages::Definitions,
        type_::Type,
        type_check::LocalId,
    },
    indexmap::IndexMap,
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

    /// Lay the locals out end to end, in declaration order.
    pub fn frame_layout(&self, context: Definitions<'_>) -> Result<FrameLayout> {
        let mut offset = DROP_ARG_MEMORY.end;
        let mut locals = IndexMap::new();
        for (local, type_) in &self.locals {
            // The local's own name is a better location for an unsized-type error than
            // the call site the frame is being built for.
            let size = type_.byte_size(context).or_err_span(local.ident())?;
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
        mapping: &ParamMapping,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        if mapping.is_empty() {
            return Ok(self.clone());
        }
        let mut locals = IndexMap::with_capacity(self.locals.len());
        for (local, type_) in &self.locals {
            locals.insert(
                local.clone(),
                type_.substitute_params(context, mapping, error_level)?,
            );
        }
        Ok(Self {
            name: self.name.clone(),
            locals,
            arguments: self.arguments.clone(),
            return_place: self.return_place.clone(),
            block: self
                .block
                .substitute_params(context, mapping, error_level)?,
            bounds: self
                .bounds
                .substitute_params(context, mapping, None, error_level)?,
        })
    }
}
