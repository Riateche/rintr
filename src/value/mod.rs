mod deferred_deref;
mod enum_value;
mod fields_value;
mod primitive_value;
mod ref_value;
mod struct_value;
mod value_box;

pub use {
    deferred_deref::DeferredDeref,
    enum_value::EnumValue,
    fields_value::FieldsValueKind,
    ref_value::{RefMutValue, RefValue},
    struct_value::StructValue,
    value_box::ValueBox,
};

use {
    crate::{
        definitions::{FunctionDefinition, MethodDefinition},
        type_::Type,
    },
    std::{any::Any, fmt::Debug},
};

pub trait Value: Any + Debug + Send + Sync {
    fn type_(&self) -> Type;

    // TODO: replace with proper Display dispatch.
    fn display(&self) -> String;
}

impl dyn Value {
    pub fn is<T: Value>(&self) -> bool {
        (self as &dyn Any).is::<T>()
    }

    pub fn downcast_ref<T: Value>(&self) -> Option<&T> {
        (self as &dyn Any).downcast_ref::<T>()
    }

    pub fn downcast_mut<T: Value>(&mut self) -> Option<&mut T> {
        (self as &mut dyn Any).downcast_mut::<T>()
    }
}

/// Provides `Type` value corresponding to this type.
/// Useful in generic code.
/// Not implemented by types that can represent various `Type`s
/// (e.g. `EnumValue`).
pub(crate) trait TypeToConstRintrType {
    const RINTR_TYPE: Type;
}

#[derive(Debug, Clone)]
pub struct FnValue(pub FunctionDefinition);

impl Value for FnValue {
    fn type_(&self) -> Type {
        Type::Fn(Box::new(self.0.fn_type().clone()))
    }

    fn display(&self) -> String {
        self.0.ident().to_string()
    }
}

#[derive(Debug, Clone)]
pub struct MethodValue(pub MethodDefinition);

impl Value for MethodValue {
    fn type_(&self) -> Type {
        Type::Fn(Box::new(self.0.fn_type().clone()))
    }

    fn display(&self) -> String {
        self.0.ident().to_string()
    }
}
