use {
    crate::{
        definitions::{EnumDefinition, FunctionDefinition},
        type_::Type,
    },
    std::{any::Any, fmt::Debug},
};

pub trait Value: Any + Debug {
    fn type_(&self) -> Type;
    fn clone_box(&self) -> Box<dyn Value>;
    // TODO: replace with proper Display dispatch.
    fn display(&self) -> String;
}

impl dyn Value {
    pub fn downcast_ref<T: Value>(&self) -> Option<&T> {
        (self as &dyn Any).downcast_ref::<T>()
    }

    #[expect(dead_code)]
    pub fn downcast_mut<T: Value>(&mut self) -> Option<&mut T> {
        (self as &mut dyn Any).downcast_mut::<T>()
    }
}

#[derive(Debug, Clone)]
pub struct UnitValue;

impl Value for UnitValue {
    fn type_(&self) -> Type {
        Type::Unit
    }

    fn clone_box(&self) -> Box<dyn Value> {
        Box::new(self.clone())
    }

    fn display(&self) -> String {
        "()".to_string()
    }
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

    fn display(&self) -> String {
        self.0.to_string()
    }
}

#[derive(Debug, Clone)]
pub struct EnumValue {
    pub type_: EnumDefinition,
    pub variant: String,
}

impl Value for EnumValue {
    fn type_(&self) -> Type {
        Type::Enum(self.type_.clone())
    }

    fn clone_box(&self) -> Box<dyn Value> {
        Box::new(self.clone())
    }

    fn display(&self) -> String {
        self.variant.clone()
    }
}

#[derive(Debug, Clone)]
pub struct BoolValue(pub bool);

impl Value for BoolValue {
    fn type_(&self) -> Type {
        Type::Bool
    }

    fn clone_box(&self) -> Box<dyn Value> {
        Box::new(self.clone())
    }

    fn display(&self) -> String {
        self.0.to_string()
    }
}

#[derive(Debug, Clone)]
pub struct FnValue(pub FunctionDefinition);

impl Value for FnValue {
    fn type_(&self) -> Type {
        Type::Fn(Box::new(self.0.fn_type.clone()))
    }

    fn clone_box(&self) -> Box<dyn Value> {
        Box::new(self.clone())
    }

    fn display(&self) -> String {
        self.0.ident().to_string()
    }
}
