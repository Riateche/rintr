use {
    crate::type_::Type,
    std::{any::Any, fmt::Debug},
};

pub trait Value: Any + Debug {
    fn type_(&self) -> Type;
    fn clone_box(&self) -> Box<dyn Value>;
}

#[derive(Debug, Clone)]
pub struct U32Value(pub u32);

impl Value for U32Value {
    fn type_(&self) -> Type {
        Type::U32
    }

    fn clone_box(&self) -> Box<dyn Value> {
        Box::new(self.clone())
    }
}
