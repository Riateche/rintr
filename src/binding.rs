use {
    crate::{
        analysis::LocalBindingIdent,
        bail,
        definitions::{Bounds, TypeParameter},
        error::{Context, ErrorLevel, Result},
        scope_path::ScopePath,
        type_::Type,
    },
    indexmap::IndexMap,
};

/// A name introduced in a scope during analysis.
///
/// Only the name matters: values live in the execution frame, keyed by binding site.
#[derive(Debug)]
pub struct Binding {
    ident: LocalBindingIdent,
}

impl Binding {
    pub fn new(ident: LocalBindingIdent) -> Self {
        Self { ident }
    }

    pub fn ident(&self) -> &LocalBindingIdent {
        &self.ident
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingFrameKind {
    Function,
    Block,
    Const,
    TraitDefault,
    Declaration,
}

impl BindingFrameKind {
    pub fn is_transparent(&self) -> bool {
        match self {
            BindingFrameKind::Function
            | BindingFrameKind::Const
            | BindingFrameKind::TraitDefault
            | BindingFrameKind::Declaration => false,
            BindingFrameKind::Block => true,
        }
    }
}

#[derive(Debug)]
pub struct BindingFrame {
    kind: BindingFrameKind,
    scope_path: ScopePath,
    bindings: Vec<Binding>,
    generics: IndexMap<TypeParameter, Type>,
    bounds: Bounds,
}

impl BindingFrame {
    pub fn new(kind: BindingFrameKind, scope_path: ScopePath) -> Self {
        Self {
            kind,
            scope_path,
            bindings: Vec::new(),
            generics: IndexMap::new(),
            bounds: Bounds::empty(),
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

    #[expect(dead_code)]
    pub fn set_generics(&mut self, generics: IndexMap<TypeParameter, Type>) {
        self.generics = generics;
    }
    pub fn add_generic(&mut self, param: TypeParameter, type_: Type) {
        self.generics.insert(param, type_);
    }

    pub fn add_bounds(&mut self, bounds: &Bounds) {
        self.bounds.append(bounds);
    }

    pub fn bounds(&self) -> &Bounds {
        &self.bounds
    }

    pub fn kind(&self) -> BindingFrameKind {
        self.kind
    }

    pub fn generics(&self) -> &IndexMap<TypeParameter, Type> {
        &self.generics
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
                format!("found leftover binding frames: {:?}", self.0)
            );
        }
        Ok(())
    }
}
