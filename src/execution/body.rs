use {
    crate::{
        ErrorLevel, Result, ScopePath, bail,
        borrow_check::ClosureRegion,
        definitions::{Knowns, SubstitutionContext},
        error::{Context, WithErrSpan},
        execution::{
            Block, FrameLayout, InitFlags, format::BodyDisplay, frame_layout::DROP_ARG_MEMORY,
        },
        packages::Definitions,
        type_::{FnType, Type},
        type_check::LocalId,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::cmp::max,
    syn::Ident,
};

/// What the source says a body is.
#[derive(Debug, Clone)]
pub enum BodyKind {
    /// The body of a declared function, with its signature as it is written: its lifetimes
    /// are the ones the body cannot choose.
    Function(FnType),
    /// The value of a const or a static, which borrows nothing that ever goes away.
    Const,
    /// No signature is written down: a closure, or a body that was generated.
    Closure,
}

/// A type as the source writes it, where it names a lifetime.
#[derive(Debug, Clone)]
pub struct WrittenType {
    pub type_: Type,
    pub span: Span,
}

impl WrittenType {
    pub(super) fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            type_: self.type_.substitute_params(context)?,
            span: self.span.clone(),
        })
    }
}

/// A local of a lowered body.
#[derive(Debug, Clone)]
pub struct LocalDeclaration {
    /// The type of the local, as inference has it: without lifetimes.
    pub type_: Type,
    /// The type the source writes for the local, if it names a lifetime: in a `let`, or
    /// for an argument or the result of a closure. The local has these lifetimes
    /// wherever it is used.
    pub written_type: Option<WrittenType>,
    /// Whether lowering made the local up: a temporary, a local that receives an argument
    /// bound by a pattern, or the return place. The rest are variables of the source.
    pub is_generated: bool,
}

/// A lowered function or const body.
#[derive(Debug, Clone)]
pub struct Body {
    primary_span: Span,
    ident: Option<Ident>,
    /// Where the body is declared.
    scope_path: ScopePath,
    kind: BodyKind,
    locals: IndexMap<LocalId, LocalDeclaration>,
    arguments: Vec<LocalId>,
    return_place: LocalId,
    block: Block,
    /// Places that need initialization status tracking at runtime.
    /// Storage for them is decided per instantiation by [`Body::frame_layout`].
    flags: InitFlags,
    frame_layout: Option<FrameLayout>,
    /// The bounds in effect where the body is declared.
    knowns: Knowns,
    /// What the body of a closure needs of the lifetimes its caller chooses: see
    /// [`ClosureRegion`]. Empty for any other body.
    closure_requirements: Vec<(ClosureRegion, ClosureRegion)>,
}

impl Body {
    /// Build a body, checking the invariants that cannot be expressed in the types.
    #[allow(clippy::too_many_arguments)] // TODO: fix
    pub fn new(
        primary_span: Span,
        ident: Option<Ident>,
        scope_path: ScopePath,
        kind: BodyKind,
        locals: IndexMap<LocalId, LocalDeclaration>,
        arguments: Vec<LocalId>,
        return_place: LocalId,
        block: Block,
        flags: InitFlags,
        knowns: Knowns,
        context: Definitions<'_>,
    ) -> Result<Self> {
        Self::new_inner(
            primary_span,
            ident,
            scope_path,
            kind,
            locals,
            arguments,
            return_place,
            block,
            flags,
            knowns,
            Some(context),
        )
    }

    #[cfg(test)]
    pub fn new_for_test(
        ident: Ident,
        locals: IndexMap<LocalId, Type>,
        arguments: Vec<LocalId>,
        return_place: LocalId,
        block: Block,
        flags: InitFlags,
        knowns: Knowns,
    ) -> Result<Self> {
        let locals = locals
            .into_iter()
            .map(|(local, type_)| {
                let declaration = LocalDeclaration {
                    type_,
                    written_type: None,
                    is_generated: false,
                };
                (local, declaration)
            })
            .collect();
        Self::new_inner(
            ident.span().clone(),
            Some(ident),
            ScopePath::new_package_root(crate::CORE_PACKAGE_ID.clone()),
            BodyKind::Closure,
            locals,
            arguments,
            return_place,
            block,
            flags,
            knowns,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)] // TODO: fix
    fn new_inner(
        primary_span: Span,
        ident: Option<Ident>,
        scope_path: ScopePath,
        kind: BodyKind,
        locals: IndexMap<LocalId, LocalDeclaration>,
        arguments: Vec<LocalId>,
        return_place: LocalId,
        block: Block,
        flags: InitFlags,
        knowns: Knowns,
        context: Option<Definitions<'_>>,
    ) -> Result<Self> {
        for (local, LocalDeclaration { type_, .. }) in &locals {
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
        block.try_for_each_place(&mut |place| {
            if !locals.contains_key(&place.local) {
                bail!(
                    ErrorLevel::Detailed,
                    "`{}` is used in the body but is not among its locals",
                    place.local.ident()
                );
            }
            Ok(())
        })?;
        Ok(Self {
            primary_span,
            frame_layout: if let Some(context) = context {
                frame_layout(&flags, &locals, context)?
            } else {
                None
            },
            ident,
            scope_path,
            kind,
            locals,
            arguments,
            return_place,
            block,
            flags,
            knowns,
            closure_requirements: Vec::new(),
        })
    }

    /// Record what the borrow checker found the body of a closure to need.
    pub fn with_closure_requirements(
        mut self,
        requirements: Vec<(ClosureRegion, ClosureRegion)>,
    ) -> Self {
        self.closure_requirements = requirements;
        self
    }

    /// What everything borrowed for the first lifetime has to be borrowed for as well, by
    /// whoever calls the closure this is the body of.
    pub fn closure_requirements(&self) -> &[(ClosureRegion, ClosureRegion)] {
        &self.closure_requirements
    }

    /// Whether `local` is one lowering made up, rather than a variable of the source.
    pub fn is_generated(&self, local: &LocalId) -> bool {
        self.locals
            .get(local)
            .is_some_and(|local| local.is_generated)
    }

    /// Where the body is declared.
    pub fn scope_path(&self) -> &ScopePath {
        &self.scope_path
    }

    pub fn kind(&self) -> &BodyKind {
        &self.kind
    }

    /// The bounds in effect where the body is declared.
    pub fn knowns(&self) -> &Knowns {
        &self.knowns
    }

    pub fn ident(&self) -> Option<&Ident> {
        self.ident.as_ref()
    }

    pub fn locals(&self) -> &IndexMap<LocalId, LocalDeclaration> {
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
        self.locals.get(local).map(|local| &local.type_)
    }

    pub fn flags(&self) -> &InitFlags {
        &self.flags
    }

    /// Render as Rust-like source. For debugging and for snapshot tests.
    pub fn display(&self) -> BodyDisplay<'_> {
        BodyDisplay::new(self)
    }

    /// Instantiate this body's generic parameters.
    ///
    /// Only a few things mention a type: the `locals` map, the signature, the definitions
    /// an rvalue names, the types that are written, and the patterns. Places do not -- a place is a `LocalId` and a list of positions --
    /// which is what makes this a fraction of the size of the analysed IR's version.
    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        if context.mapping.is_empty() {
            return Ok(self.clone());
        }
        let knowns = self
            .knowns
            .substitute_params(context)?
            .with(context.knowns.clone());
        let context = context.with_knowns(&knowns);

        let mut locals = IndexMap::with_capacity(self.locals.len());
        for (local, declaration) in &self.locals {
            let declaration = LocalDeclaration {
                type_: declaration.type_.substitute_params(context)?,
                written_type: declaration
                    .written_type
                    .as_ref()
                    .map(|written| written.substitute_params(context))
                    .transpose()?,
                is_generated: declaration.is_generated,
            };
            locals.insert(local.clone(), declaration);
        }
        let kind = match &self.kind {
            BodyKind::Function(signature) => {
                BodyKind::Function(signature.substitute_params(context)?)
            }
            BodyKind::Const => BodyKind::Const,
            BodyKind::Closure => BodyKind::Closure,
        };
        Ok(Self {
            frame_layout: frame_layout(&self.flags, &locals, context.definitions)?,
            primary_span: self.primary_span.clone(),
            ident: self.ident.clone(),
            scope_path: self.scope_path.clone(),
            kind,
            locals,
            arguments: self.arguments.clone(),
            return_place: self.return_place.clone(),
            block: self.block.substitute_params(context)?,
            // Places mention no types, so the flag table survives substitution unchanged.
            flags: self.flags.clone(),
            knowns,
            closure_requirements: self.closure_requirements.clone(),
        })
    }

    pub fn frame_layout(&self) -> Option<&FrameLayout> {
        self.frame_layout.as_ref()
    }

    pub fn primary_span(&self) -> &Span {
        &self.primary_span
    }
}

/// Lay the flags out, then the locals in declaration order, each on its own alignment.
///
/// One byte per flag, in flag order, so a flag's subtree -- which is a contiguous range of
/// [`FlagId`](crate::execution::FlagId)s -- is a contiguous range of bytes, and setting a
/// whole value's state is one write rather than one per part. Flags come first so they form
/// a single range a new frame can zero in one go, and because being one-aligned they never
/// shift what follows.
fn frame_layout(
    flags: &InitFlags,
    locals: &IndexMap<LocalId, LocalDeclaration>,
    context: Definitions<'_>,
) -> Result<Option<FrameLayout>> {
    if locals.values().any(|local| local.type_.has_params()) {
        return Ok(None);
    }

    let flags_memory = DROP_ARG_MEMORY.end..DROP_ARG_MEMORY.end + flags.len();
    let mut offset = flags_memory.end;
    let mut output_locals = IndexMap::new();
    // `DROP_ARG_MEMORY` sits at offset 0 and holds an address, so the frame needs at least a
    // word's alignment however little its locals ask for.
    let mut alignment = align_of::<usize>();
    for (local, LocalDeclaration { type_, .. }) in locals {
        // The local's own name is a better location for an unsized-type error than
        // the call site the frame is being built for.
        let layout = type_.memory_layout(context).or_err_span(local.ident())?;
        let size = layout
            .size
            .context(
                ErrorLevel::Detailed,
                format!("{} has no known size", type_.description_for_error()),
            )
            .or_err_span(local.ident())?;
        offset = offset.next_multiple_of(layout.alignment);
        output_locals.insert(local.clone(), offset..offset + size);
        offset += size;
        alignment = max(alignment, layout.alignment);
    }
    Ok(Some(FrameLayout {
        locals: output_locals,
        init_flags_memory: flags_memory,
        size: offset,
        alignment,
    }))
}
