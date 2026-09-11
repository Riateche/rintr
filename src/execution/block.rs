use {
    crate::{
        ErrorLevel, Result,
        execution::{Statement, place::Place},
        packages::Definitions,
        type_::Type,
        type_check::LocalId,
    },
    indexmap::IndexMap,
};

#[derive(Debug, Clone, Default)]
pub struct Block {
    pub statements: Vec<Statement>,
    pub temporaries: Vec<LocalId>,
}

impl Block {
    pub fn new(statements: Vec<Statement>, temporaries: Vec<LocalId>) -> Self {
        Self {
            statements,
            temporaries,
        }
    }

    /// Visit every place mentioned anywhere in this block, including nested blocks.
    pub fn for_each_place(&self, f: &mut impl FnMut(&Place)) {
        for statement in &self.statements {
            statement.for_each_place(f);
        }
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            statements: self
                .statements
                .iter()
                .map(|statement| statement.substitute_params(context, mapping, error_level))
                .collect::<Result<_>>()?,
            temporaries: self.temporaries.clone(),
        })
    }
}
