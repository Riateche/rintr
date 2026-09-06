use crate::{error::Result, packages::Packages, scope::Scope, scope_path::ScopePath};

pub struct ScopeWalker<'a> {
    current_path: ScopePath,
    scopes: &'a Packages,
}

impl<'a> ScopeWalker<'a> {
    pub fn new(scopes: &'a Packages, start_path: ScopePath) -> Self {
        Self {
            current_path: start_path,
            scopes,
        }
    }

    pub fn current(&self) -> Result<&Scope> {
        self.scopes.scope(&self.current_path)
    }

    pub fn go_to_parent(&mut self) -> bool {
        let new_path = self.current_path.parent();
        let ok = new_path.is_some();
        if let Some(new_path) = new_path {
            self.current_path = new_path;
        }
        ok
    }

    pub fn current_path(&self) -> &ScopePath {
        &self.current_path
    }
}
