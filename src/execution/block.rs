use {
    crate::{
        Result,
        definitions::SubstitutionContext,
        execution::{Statement, place::Place},
        type_check::LocalId,
    },
    proc_macro2::Span,
};

#[derive(Debug, Clone)]
pub struct Block {
    pub statements: Vec<Statement>,
    pub temporaries: Vec<LocalId>,
    /// Where the block's scope ends, for a diagnostic about a value that is dropped there:
    /// the closing brace of a block the source has, and otherwise the construct this block
    /// was made for.
    #[allow(dead_code)] // Read by the borrow checker.
    pub scope_end: Span,
}

impl Block {
    pub fn new(statements: Vec<Statement>, temporaries: Vec<LocalId>, scope_end: Span) -> Self {
        Self {
            statements,
            temporaries,
            scope_end,
        }
    }

    /// A block that does nothing.
    pub fn empty(scope_end: Span) -> Self {
        Self::new(Vec::new(), Vec::new(), scope_end)
    }

    /// Visit every place mentioned anywhere in this block, including nested blocks.
    pub fn try_for_each_place(&self, f: &mut impl FnMut(&Place) -> Result<()>) -> Result<()> {
        for statement in &self.statements {
            statement.try_for_each_place(f)?;
        }
        Ok(())
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            statements: self
                .statements
                .iter()
                .map(|statement| statement.substitute_params(context))
                .collect::<Result<_>>()?,
            temporaries: self.temporaries.clone(),
            scope_end: self.scope_end.clone(),
        })
    }
}
