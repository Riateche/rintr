use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        scoped,
        type_check::{context::AnalysisContext, expression::Expression, pattern::Pattern},
    },
    serde::{Deserialize, Serialize},
};

/// The condition of an `if` or a `while`: items joined by `&&`, evaluated left to right.
///
/// A condition with no `let` in it is a single [`Subcondition::Bool`].
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct Condition {
    // Subconditions are joined by `&&`, i.e. they all must be true for a condition to be true.
    pub items: Vec<Subcondition>,
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub enum Subcondition {
    Bool(Expression),
    /// `let pattern = scrutinee`.
    Let {
        scrutinee: Expression,
        pattern: Pattern,
    },
}

impl Condition {
    /// Build the condition in the scope `context` has already entered.
    pub fn new(condition: &scoped::Condition, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let mut items = Vec::with_capacity(condition.items.len());
        for item in &condition.items {
            items.push(match item {
                scoped::Subcondition::Bool(expr) => {
                    Subcondition::Bool(Expression::new(expr, context)?)
                }
                scoped::Subcondition::Let { pat, scrutinee } => {
                    // A pattern's bindings are visible to everything built after it in that scope: the
                    // subconditions that follow, and whatever the caller builds next. So each scrutinee is built
                    // before its own pattern, which keeps the bindings out of it.
                    let scrutinee = Expression::new(scrutinee, context)?;
                    let pattern = Pattern::new((**pat).clone(), context)?;
                    Subcondition::Let { scrutinee, pattern }
                }
            });
        }
        Ok(Self { items })
    }

    /// The condition as a plain expression, if it has no `let` in it.
    pub fn as_bool(&self) -> Option<&Expression> {
        match &*self.items {
            [Subcondition::Bool(expression)] => Some(expression),
            _ => None,
        }
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let items = self
            .items
            .iter()
            .map(|item| {
                Ok(match item {
                    Subcondition::Bool(expression) => {
                        Subcondition::Bool(expression.substitute_params(context)?)
                    }
                    Subcondition::Let { scrutinee, pattern } => Subcondition::Let {
                        scrutinee: scrutinee.substitute_params(context)?,
                        pattern: pattern.substitute_params(context)?,
                    },
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self { items })
    }
}
