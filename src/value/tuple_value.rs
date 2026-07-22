use {
    crate::{
        type_::{TupleType, Type},
        value::{Value, ValueBox},
    },
    itertools::Itertools,
};

#[derive(Debug)]
pub struct TupleValue(Vec<ValueBox>);

impl TupleValue {
    pub const UNIT: Self = Self(Vec::new());

    pub fn new(fields: Vec<ValueBox>) -> Self {
        Self(fields)
    }

    pub fn fields(&self) -> &[ValueBox] {
        &self.0
    }

    #[expect(dead_code)]
    pub fn into_fields(self) -> Vec<ValueBox> {
        self.0
    }
}

impl Value for TupleValue {
    fn type_(&self) -> Type {
        Type::Tuple(TupleType::new(
            self.0.iter().map(|v| v.type_().clone()).collect(),
        ))
    }

    fn display(&self) -> String {
        format!(
            "({}{})",
            self.0
                .iter()
                .map(|v| v.display().unwrap_or_else(|_| "<error>".into()))
                .format(", "),
            if self.0.len() == 1 { "," } else { "" },
        )
    }
}
