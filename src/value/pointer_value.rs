use {
    crate::{
        Result,
        context::InterpreterContext,
        type_::{PointerType, Type},
        value::Value,
    },
    proc_macro2::Span,
};

#[derive(Debug)]
pub struct PointerValue {
    value: usize,
    type_: PointerType,
}

impl PointerValue {
    pub fn new(type_: PointerType, value: usize) -> Self {
        Self { type_, value }
    }

    #[allow(dead_code)]
    pub fn value(&self) -> usize {
        self.value
    }
}

impl Value for PointerValue {
    fn type_(&self) -> Type {
        self.type_.clone().into()
    }

    fn to_bytes(&self, _context: &InterpreterContext, _span: &Span) -> Result<Vec<u8>> {
        Ok(self.value.to_ne_bytes().into())
    }

    fn display(&self) -> String {
        format!("{:#x}", self.value)
    }
}
