use {
    anyhow::Context,
    crate::type_::Type,
    std::{any::Any, fmt::Debug},
};

pub trait Value: Any + Debug {
    fn type_(&self) -> Type;
    fn clone_box(&self) -> Box<dyn Value>;
    // TODO: replace with proper trait/operator dispatch.
    fn add(&self, other: &dyn Value) -> anyhow::Result<Box<dyn Value>>;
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

    fn add(&self, other: &dyn Value) -> anyhow::Result<Box<dyn Value>> {
        let other_any: &dyn Any = other;
        let rhs = other_any
            .downcast_ref::<U32Value>()
            .context("cannot add u32 with non-u32 value")?;
        let sum = self
            .0
            .checked_add(rhs.0)
            .context("attempt to add with overflow")?;
        Ok(Box::new(U32Value(sum)))
    }
}
