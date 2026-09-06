use {
    crate::{
        bail,
        error::{ErrorLevel, Result, unsupported},
        execution::MemoryRef,
        packages::Definitions,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::fmt::{self, Display},
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SliceType {
    item: Box<Type>,
}

impl SliceType {
    pub fn new(item: Type) -> Self {
        Self {
            item: Box::new(item),
        }
    }

    pub fn item(&self) -> &Type {
        &self.item
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self::new(self.item.substitute_params(
            context,
            span,
            mapping,
            error_level,
        )?))
    }

    pub fn description_for_error(&self) -> String {
        format!("type `{}`", self)
    }

    pub fn try_byte_size(&self, _context: Definitions<'_>, _span: &Span) -> Result<Option<usize>> {
        // TODO: wide pointers
        Ok(None)
    }

    pub fn display_value(
        &self,
        _memory: &MemoryRef,
        _context: Definitions<'_>,
        span: &Span,
    ) -> Result<String> {
        bail!(unsupported(span, "slice type", ErrorLevel::Detailed))
    }
}

impl Display for SliceType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}]", self.item)
    }
}
