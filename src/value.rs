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

/// Provides `Type` value corresponding to this type.
/// Useful in generic code.
/// Not implemented by types that can represent various `Type`s
/// (e.g. `EnumValue`).
pub(crate) trait TypeToConstRintrType {
    const RINTR_TYPE: Type;
}

impl Value for () {
    fn type_(&self) -> Type {
        Type::Unit
    }

    fn clone_box(&self) -> Box<dyn Value> {
        Box::new(())
    }

    fn display(&self) -> String {
        "()".to_string()
    }
}
impl TypeToConstRintrType for () {
    const RINTR_TYPE: Type = Type::Unit;
}
impl TypeToConstRintrType for bool {
    const RINTR_TYPE: Type = Type::Bool;
}
impl TypeToConstRintrType for char {
    const RINTR_TYPE: Type = Type::Char;
}

impl TypeToConstRintrType for i8 {
    const RINTR_TYPE: Type = Type::I8;
}
impl TypeToConstRintrType for i16 {
    const RINTR_TYPE: Type = Type::I16;
}
impl TypeToConstRintrType for i32 {
    const RINTR_TYPE: Type = Type::I32;
}
impl TypeToConstRintrType for i64 {
    const RINTR_TYPE: Type = Type::I64;
}
impl TypeToConstRintrType for i128 {
    const RINTR_TYPE: Type = Type::I128;
}
impl TypeToConstRintrType for isize {
    const RINTR_TYPE: Type = Type::ISize;
}
impl TypeToConstRintrType for u8 {
    const RINTR_TYPE: Type = Type::U8;
}
impl TypeToConstRintrType for u16 {
    const RINTR_TYPE: Type = Type::U16;
}
impl TypeToConstRintrType for u32 {
    const RINTR_TYPE: Type = Type::U32;
}
impl TypeToConstRintrType for u64 {
    const RINTR_TYPE: Type = Type::U64;
}
impl TypeToConstRintrType for u128 {
    const RINTR_TYPE: Type = Type::U128;
}
impl TypeToConstRintrType for usize {
    const RINTR_TYPE: Type = Type::USize;
}
impl TypeToConstRintrType for f32 {
    const RINTR_TYPE: Type = Type::F32;
}
impl TypeToConstRintrType for f64 {
    const RINTR_TYPE: Type = Type::F64;
}

macro_rules! impl_primitive_value {
    ($type:ty) => {
        impl Value for $type {
            fn type_(&self) -> Type {
                Self::RINTR_TYPE
            }

            fn clone_box(&self) -> Box<dyn Value> {
                Box::new(self.clone())
            }

            fn display(&self) -> String {
                self.to_string()
            }
        }
    };
}

impl_primitive_value!(bool);
impl_primitive_value!(char);
impl_primitive_value!(u8);
impl_primitive_value!(u16);
impl_primitive_value!(u32);
impl_primitive_value!(u64);
impl_primitive_value!(u128);
impl_primitive_value!(usize);
impl_primitive_value!(i8);
impl_primitive_value!(i16);
impl_primitive_value!(i32);
impl_primitive_value!(i64);
impl_primitive_value!(i128);
impl_primitive_value!(isize);
impl_primitive_value!(f32);
impl_primitive_value!(f64);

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
