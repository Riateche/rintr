use crate::type_::Type;
use std::{any::Any, fmt::Debug};

pub trait Value: Any + Debug {
    fn type_(&self) -> Type;
}

#[derive(Debug)]
pub struct U32Value(pub u32);

impl Value for U32Value {
    fn type_(&self) -> Type {
        Type::U32
    }
}
