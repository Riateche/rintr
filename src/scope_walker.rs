use crate::{Error, error::Result, scope::Scope, scope_path::ScopePath, scopes::Scopes};

pub struct ScopeWalker<'a> {
    current_path: ScopePath,
    scopes: &'a Scopes,
}

impl<'a> ScopeWalker<'a> {
    pub fn new(scopes: &'a Scopes, start_path: ScopePath) -> Self {
        Self {
            current_path: start_path,
            scopes,
        }
    }

    pub fn current(&self) -> Result<&Scope> {
        self.scopes
            .get(&self.current_path)
            .map_err(Error::from_anyhow_shim)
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
