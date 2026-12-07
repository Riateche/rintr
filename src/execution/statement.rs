//! Statements: the only things that happen.

use {
    crate::{
        definitions::SubstitutionContext,
        error::Result,
        execution::{
            Block, Rvalue, WrittenType,
            place::{Operand, Place},
        },
        type_check::{Label, LocalId, Pattern},
    },
    proc_macro2::Span,
};

/// One step of execution.
///
/// Control flow is structured rather than a graph of basic blocks: `if`, `loop` and `match`
/// carry the blocks they guard. What they do *not* carry is a value -- a value-producing `if`
/// is two branches assigning to the same place, which is what makes every value's destination
/// known statically.
#[derive(Debug, Clone)]
pub enum Statement {
    Assign {
        place: Place,
        value: Rvalue,
        span: Span,
    },
    /// Bind a pattern to a place: `let (a, b) = _1;`.
    ///
    /// A `let` whose pattern is a single binding lowers to an `Assign` instead, so this is
    /// only for destructuring. `else_block` is `let ... else`: it runs when the pattern does
    /// not match, and diverges.
    Bind {
        pattern: Box<Pattern>,
        source: Operand,
        else_block: Option<Block>,
    },
    /// The source writes a type with a lifetime for the value that is in `place` here: the
    /// value a `let` takes apart with a pattern. Does nothing when run: it is what tells
    /// the borrow checker of those lifetimes.
    ///
    /// The type written for a variable is with the variable instead: see
    /// [`LocalDeclaration`](crate::execution::LocalDeclaration).
    Ascribe {
        place: Place,
        type_: WrittenType,
    },
    If {
        condition: Operand,
        then_block: Block,
        else_block: Option<Block>,
    },
    Loop {
        label: Option<Label>,
        body: Block,
    },
    /// A labeled block: `'a: { .. }`. Same as a normal block, but supports labeled `break`s.
    ///
    /// Not a one-pass [`Statement::Loop`]: an unlabeled `break` inside a labeled block
    /// is not allowed.
    LabeledBlock {
        label: Label,
        body: Block,
    },
    Match {
        scrutinee: Operand,
        arms: Vec<Arm>,
    },
    /// Never carries a value: lowering emits the assignment before it.
    ///
    /// The span is the jump's own, so an error about it -- a `break` that reaches the top of
    /// a body, say -- points at the `break` rather than at whatever ran the body.
    Break {
        label: Option<Label>,
        span: Span,
    },
    Continue {
        label: Option<Label>,
        span: Span,
    },
    /// Never carries a value: the return place has already been assigned.
    Return {
        span: Span,
    },
    /// Statements followed by the drop of the temporaries they needed.
    TemporaryFrame {
        statements: Vec<Statement>,
        temporaries: Vec<LocalId>,
        /// Where the temporaries are dropped, for a diagnostic to point at: the end of the
        /// statement or the construct they were made for.
        scope_end: Span,
    },
}

#[derive(Debug, Clone)]
pub struct Arm {
    pub pattern: Pattern,
    /// `if` guard, as a block assigning to `guard_condition`.
    pub guard: Option<Guard>,
    pub body: Block,
}

#[derive(Debug, Clone)]
pub struct Guard {
    pub block: Block,
    pub condition: Operand,
}

impl Statement {
    /// Visit every place this statement mentions, including those in nested blocks.
    pub fn try_for_each_place(&self, f: &mut impl FnMut(&Place) -> Result<()>) -> Result<()> {
        match self {
            Statement::Assign { place, value, .. } => {
                place.try_for_each_place(f)?;
                value.try_for_each_place(f)?;
            }
            Statement::Bind {
                source, else_block, ..
            } => {
                source.try_for_each_place(f)?;
                if let Some(else_block) = else_block {
                    else_block.try_for_each_place(f)?;
                }
            }
            Statement::If {
                condition,
                then_block,
                else_block,
            } => {
                condition.try_for_each_place(f)?;
                then_block.try_for_each_place(f)?;
                if let Some(else_block) = else_block {
                    else_block.try_for_each_place(f)?;
                }
            }
            Statement::Loop { body, .. } | Statement::LabeledBlock { body, .. } => {
                body.try_for_each_place(f)?
            }
            Statement::Match { scrutinee, arms } => {
                scrutinee.try_for_each_place(f)?;
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        guard.block.try_for_each_place(f)?;
                        guard.condition.try_for_each_place(f)?;
                    }
                    arm.body.try_for_each_place(f)?;
                }
            }
            Statement::Ascribe { place, .. } => place.try_for_each_place(f)?,
            Statement::Break { .. } | Statement::Continue { .. } | Statement::Return { .. } => {}
            Statement::TemporaryFrame { statements, .. } => {
                for statement in statements {
                    statement.try_for_each_place(f)?;
                }
            }
        }
        Ok(())
    }
}

impl Statement {
    pub(super) fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let block = |block: &Block| block.substitute_params(context);
        Ok(match self {
            Statement::Assign {
                place,
                value,
                span: assign_span,
            } => Statement::Assign {
                place: place.clone(),
                value: value.substitute_params(context)?,
                span: assign_span.clone(),
            },
            Statement::Bind {
                pattern,
                source,
                else_block,
            } => Statement::Bind {
                pattern: Box::new(pattern.substitute_params(context)?),
                source: source.substitute_params(context)?,
                else_block: else_block.as_ref().map(block).transpose()?,
            },
            Statement::Ascribe { place, type_ } => Statement::Ascribe {
                place: place.clone(),
                type_: type_.substitute_params(context)?,
            },
            Statement::If {
                condition,
                then_block,
                else_block,
            } => Statement::If {
                condition: condition.substitute_params(context)?,
                then_block: block(then_block)?,
                else_block: else_block.as_ref().map(block).transpose()?,
            },
            Statement::LabeledBlock { label, body } => Statement::LabeledBlock {
                label: label.clone(),
                body: body.substitute_params(context)?,
            },
            Statement::Loop { label, body } => Statement::Loop {
                label: label.clone(),
                body: block(body)?,
            },
            Statement::Match { scrutinee, arms } => Statement::Match {
                scrutinee: scrutinee.substitute_params(context)?,
                arms: arms
                    .iter()
                    .map(|arm| {
                        Ok(Arm {
                            pattern: arm.pattern.substitute_params(context)?,
                            guard: match &arm.guard {
                                Some(guard) => Some(Guard {
                                    block: block(&guard.block)?,
                                    condition: guard.condition.clone(),
                                }),
                                None => None,
                            },
                            body: block(&arm.body)?,
                        })
                    })
                    .collect::<Result<_>>()?,
            },
            Statement::Break { label, span } => Statement::Break {
                label: label.clone(),
                span: span.clone(),
            },
            Statement::Continue { label, span } => Statement::Continue {
                label: label.clone(),
                span: span.clone(),
            },
            Statement::Return { span } => Statement::Return { span: span.clone() },
            Statement::TemporaryFrame {
                statements,
                temporaries,
                scope_end,
            } => Statement::TemporaryFrame {
                statements: statements
                    .iter()
                    .map(|s| s.substitute_params(context))
                    .collect::<Result<Vec<_>>>()?,
                temporaries: temporaries.clone(),
                scope_end: scope_end.clone(),
            },
        })
    }
}
