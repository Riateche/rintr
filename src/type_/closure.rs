use {
    crate::{PackageId, ScopePath, definitions::SubstitutionContext, error::Result},
    serde::{Deserialize, Serialize},
    std::fmt,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ClosureType {
    closure_scope_path: ScopePath,
}

impl ClosureType {
    pub fn new(closure_scope_path: ScopePath) -> Self {
        Self { closure_scope_path }
    }

    pub fn closure_scope_path(&self) -> &ScopePath {
        &self.closure_scope_path
    }

    pub fn type_scope_path(&self) -> ScopePath {
        self.closure_scope_path.clone()
    }

    pub fn owner_package(&self) -> &PackageId {
        self.closure_scope_path.package_id()
    }

    pub fn substitute_params(&self, _context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(self.clone())
    }

    pub fn description_for_error(&self) -> String {
        format!("closure `{}`", self.closure_scope_path)
    }

    pub fn display_value(&self) -> Result<String> {
        // Closures don't actually implement `Debug` or `Display`, so
        // there is no canonical representation.
        Ok(self.description_for_error())
    }
}

impl fmt::Display for ClosureType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Closure({})", self.closure_scope_path)
    }
}
