use {
    crate::{trait_::TraitDefinition, type_::Type, value::ValueBox},
    proc_macro2::Span,
    std::sync::Arc,
    syn::Ident,
};

#[derive(Debug, Clone)]
pub struct Method {
    /// Type this method belongs to (type of `Self`).
    #[expect(dead_code)]
    pub self_type: Type,
    /// Trait, if this is a trait impl method.
    #[expect(dead_code)]
    pub trait_: Option<TraitDefinition>,

    /// Whether this method has a `self` argument.
    pub has_receiver_argument: bool,
    pub name: Ident,
    /// Including receiver argument.
    pub arguments: Vec<Type>,
    pub return_type: Type,
    pub kind: MethodKind,
}

impl Method {
    pub fn receiver_type(&self) -> Option<&Type> {
        if self.has_receiver_argument {
            Some(&self.arguments[0])
        } else {
            None
        }
    }

    pub fn arguments_excluding_receiver(&self) -> &[Type] {
        if self.has_receiver_argument {
            &self.arguments[1..]
        } else {
            &self.arguments
        }
    }
}

type BuiltinFn = Arc<dyn Fn(&[(Span, ValueBox)]) -> anyhow::Result<ValueBox> + Send + Sync>;

#[derive(Clone)]
pub enum MethodKind {
    Normal(Arc<syn::ItemFn>),
    // TODO: check return type
    Builtin(BuiltinFn),
}

impl std::fmt::Debug for MethodKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Normal(_) => write!(f, "Normal(..)"),
            Self::Builtin(_) => write!(f, "BuiltIn(..)"),
        }
    }
}
