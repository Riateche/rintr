use {
    crate::{
        context::InterpreterContext,
        type_::Type,
        value::{TypeToConstRintrType, Value},
    },
    proc_macro2::Span,
};

impl TypeToConstRintrType for bool {
    const RINTR_TYPE: Type = Type::BOOL;
}
impl TypeToConstRintrType for char {
    const RINTR_TYPE: Type = Type::CHAR;
}

impl TypeToConstRintrType for f32 {
    const RINTR_TYPE: Type = Type::F32;
}
impl TypeToConstRintrType for f64 {
    const RINTR_TYPE: Type = Type::F64;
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
    const RINTR_TYPE: Type = Type::ISIZE;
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
    const RINTR_TYPE: Type = Type::USIZE;
}

macro_rules! impl_primitive_value {
    ($type:ty) => {
        impl Value for $type {
            fn type_(&self) -> Type {
                Self::RINTR_TYPE
            }

            fn to_bytes(
                &self,
                _context: &InterpreterContext,
                _span: &Span,
            ) -> anyhow::Result<Vec<u8>> {
                Ok(self.to_ne_bytes().into())
            }

            fn display(&self) -> String {
                self.to_string()
            }
        }
    };
}

impl Value for bool {
    fn type_(&self) -> Type {
        Self::RINTR_TYPE
    }

    fn to_bytes(&self, _context: &InterpreterContext, _span: &Span) -> anyhow::Result<Vec<u8>> {
        Ok(vec![u8::from(*self)])
    }

    fn display(&self) -> String {
        self.to_string()
    }
}

impl Value for char {
    fn type_(&self) -> Type {
        Self::RINTR_TYPE
    }

    fn to_bytes(&self, _context: &InterpreterContext, _span: &Span) -> anyhow::Result<Vec<u8>> {
        Ok(u32::from(*self).to_ne_bytes().into())
    }

    fn display(&self) -> String {
        self.to_string()
    }
}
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
