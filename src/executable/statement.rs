//! Statements: the only things that happen.

use {
    crate::{
        analysis::Pattern,
        error::{ErrorLevel, Result},
        executable::{Block, LocalId, Operand, Place, Rvalue},
        execution::Label,
        scopes::Definitions,
        type_::Type,
    },
    indexmap::IndexMap,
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
    /// Clear a local. Emitted at the end of the block that declared it, and at the end of the
    /// statement that created it when it is a temporary.
    Drop(LocalId),
    If {
        condition: Operand,
        then_block: Block,
        else_block: Option<Block>,
    },
    Loop {
        label: Option<Label>,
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
    TemporaryFrame {
        statements: Vec<Statement>,
        temporaries: Vec<LocalId>,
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
    pub fn for_each_place(&self, f: &mut impl FnMut(&Place)) {
        match self {
            Statement::Assign { place, value, .. } => {
                place.for_each_place(f);
                value.for_each_place(f);
            }
            Statement::Bind {
                source, else_block, ..
            } => {
                source.for_each_place(f);
                if let Some(else_block) = else_block {
                    else_block.for_each_place(f);
                }
            }
            Statement::Drop(_) => {}
            Statement::If {
                condition,
                then_block,
                else_block,
            } => {
                condition.for_each_place(f);
                then_block.for_each_place(f);
                if let Some(else_block) = else_block {
                    else_block.for_each_place(f);
                }
            }
            Statement::Loop { body, .. } => body.for_each_place(f),
            Statement::Match { scrutinee, arms } => {
                scrutinee.for_each_place(f);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        guard.block.for_each_place(f);
                        guard.condition.for_each_place(f);
                    }
                    arm.body.for_each_place(f);
                }
            }
            Statement::Break { .. } | Statement::Continue { .. } | Statement::Return { .. } => {}
            Statement::TemporaryFrame { statements, .. } => {
                for statement in statements {
                    statement.for_each_place(f);
                }
            }
        }
    }
}

impl Statement {
    pub(super) fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let block = |block: &Block| block.substitute_params(context, span, mapping, error_level);
        Ok(match self {
            Statement::Assign {
                place,
                value,
                span: assign_span,
            } => Statement::Assign {
                place: place.clone(),
                value: value.substitute_params(context, span, mapping, error_level)?,
                span: assign_span.clone(),
            },
            Statement::Bind {
                pattern,
                source,
                else_block,
            } => Statement::Bind {
                pattern: Box::new(pattern.substitute_params(
                    context,
                    span,
                    mapping,
                    error_level,
                )?),
                source: source.clone(),
                else_block: else_block.as_ref().map(block).transpose()?,
            },
            Statement::Drop(local) => Statement::Drop(local.clone()),
            Statement::If {
                condition,
                then_block,
                else_block,
            } => Statement::If {
                condition: condition.clone(),
                then_block: block(then_block)?,
                else_block: else_block.as_ref().map(block).transpose()?,
            },
            Statement::Loop { label, body } => Statement::Loop {
                label: label.clone(),
                body: block(body)?,
            },
            Statement::Match { scrutinee, arms } => Statement::Match {
                scrutinee: scrutinee.clone(),
                arms: arms
                    .iter()
                    .map(|arm| {
                        Ok(Arm {
                            pattern: arm.pattern.substitute_params(
                                context,
                                span,
                                mapping,
                                error_level,
                            )?,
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
            } => Statement::TemporaryFrame {
                statements: statements
                    .iter()
                    .map(|s| s.substitute_params(context, span, mapping, error_level))
                    .collect::<Result<Vec<_>>>()?,
                temporaries: temporaries.clone(),
            },
        })
    }
}
