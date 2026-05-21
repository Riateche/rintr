use {
    crate::type_::Type,
    anyhow::{Context, bail},
    std::{any::Any, fmt::Debug},
};

pub trait Value: Any + Debug {
    fn type_(&self) -> Type;
    fn clone_box(&self) -> Box<dyn Value>;
    // TODO: replace with proper trait/operator dispatch.
    fn add(&self, other: &dyn Value) -> anyhow::Result<Box<dyn Value>> {
        bail!("cannot add `{}` to `{}`", other.type_(), self.type_());
    }

    fn bit_or(&self, other: &dyn Value) -> anyhow::Result<Box<dyn Value>> {
        bail!(
            "no implementation for `{} | {}`",
            self.type_(),
            other.type_()
        );
    }

    fn bit_and(&self, other: &dyn Value) -> anyhow::Result<Box<dyn Value>> {
        bail!(
            "no implementation for `{} & {}`",
            self.type_(),
            other.type_()
        );
    }

    fn bit_xor(&self, other: &dyn Value) -> anyhow::Result<Box<dyn Value>> {
        bail!(
            "no implementation for `{} ^ {}`",
            self.type_(),
            other.type_()
        );
    }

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

    fn add(&self, _other: &dyn Value) -> anyhow::Result<Box<dyn Value>> {
        bail!("cannot add unit values")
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

    fn add(&self, other: &dyn Value) -> anyhow::Result<Box<dyn Value>> {
        let rhs = other
            .downcast_ref::<U32Value>()
            .context("cannot add u32 with non-u32 value")?;
        let sum = self
            .0
            .checked_add(rhs.0)
            .context("attempt to add with overflow")?;
        Ok(Box::new(U32Value(sum)))
    }

    fn display(&self) -> String {
        self.0.to_string()
    }
}

#[derive(Debug, Clone)]
pub struct EnumValue {
    pub type_name: String,
    pub variant: String,
}

impl Value for EnumValue {
    fn type_(&self) -> Type {
        Type::Enum(self.type_name.clone())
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

    fn bit_or(&self, other: &dyn Value) -> anyhow::Result<Box<dyn Value>> {
        let rhs = other.downcast_ref::<BoolValue>().with_context(|| {
            format!(
                "no implementation for `{} | {}`",
                self.type_(),
                other.type_()
            )
        })?;
        Ok(Box::new(BoolValue(self.0 | rhs.0)))
    }

    fn bit_and(&self, other: &dyn Value) -> anyhow::Result<Box<dyn Value>> {
        let rhs = other.downcast_ref::<BoolValue>().with_context(|| {
            format!(
                "no implementation for `{} & {}`",
                self.type_(),
                other.type_()
            )
        })?;
        Ok(Box::new(BoolValue(self.0 & rhs.0)))
    }

    fn bit_xor(&self, other: &dyn Value) -> anyhow::Result<Box<dyn Value>> {
        let rhs = other.downcast_ref::<BoolValue>().with_context(|| {
            format!(
                "no implementation for `{} ^ {}`",
                self.type_(),
                other.type_()
            )
        })?;
        Ok(Box::new(BoolValue(self.0 ^ rhs.0)))
    }

    fn display(&self) -> String {
        self.0.to_string()
    }
}
