use {
    crate::{type_::Type, value::Value},
    std::rc::Rc,
    syn::Ident,
};

#[derive(Debug, Clone)]
pub struct Method {
    /// Type of self argument
    pub receiver_type: Type,
    pub name: Ident,
    /// Excluding receiver.
    pub arguments: Vec<Type>,
    #[expect(dead_code)]
    pub return_type: Type,
    pub kind: MethodKind,
}

type BuiltinFn = Rc<dyn Fn(&[Box<dyn Value>]) -> Box<dyn Value>>;

#[derive(Clone)]
pub enum MethodKind {
    #[expect(dead_code)]
    Normal(Rc<syn::ItemFn>),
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
