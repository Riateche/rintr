use {
    crate::{scope::ScopePath, value::Value},
    anyhow::Context as _,
    syn::Ident,
};

#[derive(Debug)]
pub struct Binding {
    ident: Ident,
    value: Box<dyn Value>,
    // TODO: track initialized-ness
}

impl Binding {
    pub fn new(ident: Ident, value: Box<dyn Value>) -> Self {
        Self { ident, value }
    }

    pub fn ident(&self) -> &Ident {
        &self.ident
    }

    pub fn value(&self) -> &dyn Value {
        &*self.value
    }

    #[expect(dead_code, reason = "unimplemented")]
    pub fn set_value(&mut self, value: Box<dyn Value>) {
        self.value = value;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingFrameKind {
    Function,
    Block,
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

    pub fn pop_frame(&mut self) -> anyhow::Result<()> {
        self.0.pop().context("no binding frame to remove")?;
        Ok(())
    }

    #[expect(dead_code, reason = "may be used later")]
    pub fn last(&self) -> anyhow::Result<&BindingFrame> {
        self.0.last().context("no binding frames")
    }

    pub fn last_mut(&mut self) -> anyhow::Result<&mut BindingFrame> {
        self.0.last_mut().context("no binding frames")
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &BindingFrame> {
        self.0.iter()
    }
}
