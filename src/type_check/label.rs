use {
    serde::{Deserialize, Serialize},
    syn::Ident,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Label {
    ident: Ident,
    /// Set for a label lowering made up. It keeps such a label apart from one of the same
    /// name in the source, so a `break` the source has can never be caught by it.
    is_generated: bool,
}

impl Label {
    /// A label for a jump the source does not spell out. `ident` has to be unique among the
    /// generated labels of a body.
    pub fn generated(ident: Ident) -> Self {
        Self {
            ident,
            is_generated: true,
        }
    }
}

impl std::fmt::Display for Label {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.ident)
    }
}

impl From<syn::Label> for Label {
    fn from(value: syn::Label) -> Self {
        Self {
            ident: value.name.ident.clone(),
            is_generated: false,
        }
    }
}

impl From<syn::Lifetime> for Label {
    fn from(value: syn::Lifetime) -> Self {
        Self {
            ident: value.ident.clone(),
            is_generated: false,
        }
    }
}
