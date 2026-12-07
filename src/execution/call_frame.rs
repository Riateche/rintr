use {
    crate::{
        Error, ErrorId, bail,
        error::{Context, ErrorLevel, Result},
        execution::{
            InitFlagId, InitFlags, LocalDeclaration, MemoryRef,
            frame_layout::DROP_ARG_MEMORY,
            place::{Operand, Place},
        },
        type_::Type,
        type_check::LocalId,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::ops::Range,
};

/// How an invocation answers `Location::caller()`.
///
/// A `#[track_caller]` function hands on the location it was given rather than the call it is
/// making, so however many annotated frames a call travels through, what gets reported stays
/// the original caller's position.
#[derive(Debug, Clone)]
pub struct CallerLocation {
    span: Span,
    /// Whether this invocation's function is `#[track_caller]`, and so hands `span` on
    /// rather than replacing it with the call it is making.
    track_caller: bool,
}

impl CallerLocation {
    pub fn entrypoint(span: Span) -> Self {
        Self {
            span,
            track_caller: false,
        }
    }

    /// The position this invocation reports, if it was handed one.
    pub fn span(&self) -> &Span {
        &self.span
    }

    /// What a call made from this frame hands to the callee.
    pub fn for_call(&self, call_site: &Span, callee_is_track_caller: bool) -> Self {
        CallerLocation {
            span: if self.track_caller {
                self.span.clone()
            } else {
                call_site.clone()
            },
            track_caller: callee_is_track_caller,
        }
    }
}

/// Locals of a single function or const invocation.
#[derive(Debug)]
pub struct CallFrame<'a> {
    stack_memory: MemoryRef,
    /// `LocalBindingIdent` has identity semantics, so every binding site in the body
    /// gets an entry of its own: shadowed bindings and bindings in sibling blocks never
    /// collide, and a recursive call gets a fresh frame.
    locals_stack_memory: &'a IndexMap<LocalId, Range<usize>>,
    locals: &'a IndexMap<LocalId, LocalDeclaration>,
    /// Places that need initialization tracking. The state
    /// itself is stored in the stack memory.
    init_flags: &'a InitFlags,
    /// One byte per flag, in flag order, so a flag's subtree is a sub-range of this.
    init_flags_memory: Range<usize>,
    caller_location: CallerLocation,
}

impl<'a> CallFrame<'a> {
    pub fn new(
        stack_memory: MemoryRef,
        locals_stack_memory: &'a IndexMap<LocalId, Range<usize>>,
        locals: &'a IndexMap<LocalId, LocalDeclaration>,
        init_flags: &'a InitFlags,
        init_flags_memory: Range<usize>,
        caller_location: CallerLocation,
    ) -> Self {
        Self {
            stack_memory,
            locals_stack_memory,
            locals,
            init_flags,
            init_flags_memory,
            caller_location,
        }
    }

    pub fn caller_location(&self) -> &CallerLocation {
        &self.caller_location
    }

    pub fn local_type(&self, local: &LocalId) -> Result<&Type> {
        self.locals
            .get(local)
            .map(|local| &local.type_)
            .context(ErrorLevel::Detailed, "unknown local")
    }

    pub fn local_memory(&self, ident: &LocalId) -> Result<MemoryRef> {
        let range = self
            .locals_stack_memory
            .get(ident)
            .context(ErrorLevel::Detailed, "unknown local binding")?;
        self.stack_memory.slice(range.clone())
    }

    /// Clear every flag, and record the flag region as initialized.
    ///
    /// The one tracked write to that region per frame -- [`Self::set_place_initialized`] and
    /// the readers below go straight to the bytes afterwards.
    pub fn set_all_uninitialized(&mut self) -> Result<()> {
        self.init_flag_memory(0..self.init_flags_memory.len())?
            .fill(0)
    }

    /// The bytes of the flags numbered `flags`, which is a range of [`FlagId`] indices -- not
    /// of frame offsets.
    fn init_flag_memory(&self, flags: Range<usize>) -> Result<MemoryRef> {
        let base = self.init_flags_memory.start;
        self.stack_memory
            .slice(base + flags.start..base + flags.end)
    }

    /// Returns true if the corresponding place has been marked as initialized.
    /// Ignores child flags.
    pub fn init_flag_value(&self, id: InitFlagId) -> Result<bool> {
        self.init_flag_memory(id.index()..id.index() + 1)?
            .all_bytes_equal_to_untracked(1)
    }

    /// Set this place's flag and every flag nested in it.
    ///
    /// Writing a whole value initializes its fields with it; moving it away takes them with it.
    /// Both are one write, because a subtree of flags is a contiguous range of bytes.
    ///
    /// Each local has a corresdponding init flag. Other places only have an init flag if
    /// there is a statement that moves out of that place. A write *through* a place (`*r = v`)
    /// doesn't require an init flag. The flag path stops at the deref.
    pub fn set_place_initialized(&mut self, place: &Place, initialized: bool) -> Result<()> {
        if !place.is_init_flag_path() {
            return Ok(());
        }
        let Some(id) = self.init_flags.exact(place) else {
            return Ok(());
        };
        // Flag memory already marked as initialized in `set_all_uninitialized`.
        self.init_flag_memory(self.init_flags.subtree(id))?
            .fill_untracked(u8::from(initialized))
    }

    /// Mark a whole local, and everything in it, initialized.
    pub fn set_initialized(&mut self, ident: LocalId) -> Result<()> {
        self.set_place_initialized(&Place::local(ident), true)
    }

    /// Whether every part of this place is initialized.
    pub fn is_place_initialized(&self, place: &Place) -> Result<bool> {
        let path = place.flag_path();
        // For a place reached through a deref, we only need to check init flag
        // for the pointer that reaches it.
        if path.projections.len() == place.projections.len()
            && let Some(id) = self.init_flags.exact(&path)
        {
            // Flag memory already marked as initialized in `set_all_uninitialized`.
            return self
                .init_flag_memory(self.init_flags.subtree(id))?
                .all_bytes_equal_to_untracked(1);
        }
        match self.init_flags.closest_parent(&path) {
            Some(id) => self.init_flag_value(id),
            None => Ok(true),
        }
    }

    /// Whether this place has an init flag of its own: something moves out of it, or out of
    /// part of it.
    pub fn has_init_flag(&self, place: &Place) -> bool {
        place.is_init_flag_path() && self.init_flags.exact(place).is_some()
    }

    /// Whether some part of this place has an init flag of its own.
    pub fn has_nested_init_flags(&self, place: &Place) -> bool {
        place.is_init_flag_path()
            && self
                .init_flags
                .exact(place)
                .is_some_and(|id| self.init_flags.subtree(id).len() > 1)
    }

    /// Whether any part of this place is initialized, i.e. whether there is anything to drop.
    pub fn is_place_partially_initialized(&self, place: &Place) -> Result<bool> {
        let Some(id) = self.init_flags.exact(&place.flag_path()) else {
            // Nothing tracks part of it, so it is all or nothing.
            return self.is_place_initialized(place);
        };
        // Flag memory already marked as initialized in `set_all_uninitialized`.
        let all_clear = self
            .init_flag_memory(self.init_flags.subtree(id))?
            .all_bytes_equal_to_untracked(0)?;
        Ok(!all_clear)
    }

    /// The place-level check behind every read.
    pub fn ensure_operand_initialized(&self, operand: &Operand) -> Result<()> {
        if self.is_place_initialized(&operand.place)? {
            return Ok(());
        }
        bail!(Error::new(
            ErrorId::UninitializedPlace,
            &operand.span,
            format!(
                "attempt to use {}`{}` without initializing it",
                if operand.place.projections.is_empty() {
                    "binding "
                } else {
                    ""
                },
                operand.place
            ),
            "uninitialized",
            ErrorLevel::Detailed
        ));
    }

    /// The check behind writing part of a value: `p.a = v` needs a `p` to write into.
    ///
    /// Rust has no way to build a struct, variant or tuple one field at a time, so the only
    /// reason a field can be written on its own is that the value is already there -- possibly
    /// minus that very field, which is what makes `p.a = v` after `drop(p.a)` legal.
    ///
    /// So every value the write reaches *through* has to be there, one flag each: `p`'s own flag
    /// speaks for the part of `p` nothing was moved out of, and a tracked `p.a` speaks for
    /// itself. An untracked prefix has nothing of its own to say -- whichever tracked ancestor
    /// covers it is checked by the same walk.
    pub fn ensure_place_writable(&self, place: &Place, span: &Span) -> Result<()> {
        let mut prefix = place.flag_path().parent();
        while let Some(current) = prefix {
            if let Some(id) = self.init_flags.exact(&current)
                && !self.init_flag_value(id)?
            {
                bail!(Error::new(
                    ErrorId::UninitializedPlace,
                    span,
                    format!(
                        "cannot assign to `{place}` while {}`{current}` is uninitialized",
                        if current.projections.is_empty() {
                            "binding "
                        } else {
                            ""
                        }
                    ),
                    "uninitialized",
                    ErrorLevel::Detailed
                ));
            }
            prefix = current.parent();
        }
        Ok(())
    }

    pub fn drop_arg_memory(&self) -> Result<MemoryRef> {
        self.stack_memory.slice(DROP_ARG_MEMORY)
    }
}
