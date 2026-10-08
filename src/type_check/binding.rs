use crate::{
    bail,
    error::{Context, ErrorLevel, Result},
    scope_path::ScopePath,
    type_check::LocalId,
};

/// A name introduced in a scope during analysis.
///
/// Only the name matters: values live in the execution frame, keyed by binding site.
#[derive(Debug)]
pub struct Binding {
    ident: LocalId,
}

impl Binding {
    pub fn new(ident: LocalId) -> Self {
        Self { ident }
    }

    pub fn ident(&self) -> &LocalId {
        &self.ident
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingFrameKind {
    Function,
    Block,
    Const,
}

impl BindingFrameKind {
    pub fn is_transparent(&self) -> bool {
        match self {
            BindingFrameKind::Function | BindingFrameKind::Const => false,
            BindingFrameKind::Block => true,
        }
    }
}

#[derive(Debug)]
pub struct BindingFrame {
    kind: BindingFrameKind,
    scope_path: ScopePath,
    bindings: Vec<Binding>,
}

impl BindingFrame {
    pub fn new(kind: BindingFrameKind, scope_path: ScopePath) -> Self {
        Self {
            kind,
            scope_path,
            bindings: Vec::new(),
        }
    }

    #[expect(dead_code, reason = "maybe we'll use it for printing stacktrace?")]
    pub fn scope_path(&self) -> &ScopePath {
        &self.scope_path
    }

    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    pub fn add_binding(&mut self, binding: Binding) {
        self.bindings.push(binding);
    }

    /// Take the bindings added since the frame held `len` of them out of scope.
    ///
    /// A `let` needs this: its pattern is built first, so that the bindings it introduces
    /// -- and the inference variables that come with them -- are created in source order,
    /// but they must not be visible while its initializer is built.
    pub fn split_off_bindings(&mut self, index: usize) -> Vec<Binding> {
        self.bindings.split_off(index)
    }

    /// Bring bindings taken out by [`Self::take_bindings_from`] back into scope.
    pub fn extend_bindings(&mut self, bindings: Vec<Binding>) {
        self.bindings.extend(bindings);
    }

    pub fn kind(&self) -> BindingFrameKind {
        self.kind
    }
}

#[derive(Debug)]
pub struct BindingFrames(Vec<BindingFrame>);

impl BindingFrames {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    pub fn push_frame(
        &mut self,
        kind: BindingFrameKind,
        scope_path: ScopePath,
    ) -> &mut BindingFrame {
        self.0.push(BindingFrame::new(kind, scope_path));
        self.0.last_mut().expect("new item was just added")
    }

    pub fn pop_frame(&mut self) -> Result<()> {
        self.0
            .pop()
            .context(ErrorLevel::Detailed, "no binding frame to remove")?;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn last(&self) -> Result<&BindingFrame> {
        self.0
            .last()
            .context(ErrorLevel::Detailed, "no binding frames")
    }

    pub fn last_mut(&mut self) -> Result<&mut BindingFrame> {
        self.0
            .last_mut()
            .context(ErrorLevel::Detailed, "no binding frames")
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &BindingFrame> {
        self.0.iter()
    }

    pub fn close(&self) -> Result<()> {
        if !self.0.is_empty() {
            bail!(
                ErrorLevel::Detailed,
                "found leftover binding frames: {:?}",
                self.0
            );
        }
        Ok(())
    }
}
