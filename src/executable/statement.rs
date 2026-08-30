//! Statements: the only things that happen.

use {
    crate::{
        analysis::Pattern,
        executable::{Block, LocalId, Place, Rvalue},
        execution::Label,
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

/// One step of execution.
///
/// Control flow is structured rather than a graph of basic blocks: `if`, `loop` and `match`
/// carry the blocks they guard. What they do *not* carry is a value -- a value-producing `if`
/// is two branches assigning to the same place, which is what makes every value's destination
/// known statically.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Statement {
    Assign {
        place: Place,
        value: Rvalue,
        #[serde(skip, default = "Span::call_site")]
        span: Span,
    },
    /// Clear a local. Emitted at the end of the block that declared it, and at the end of the
    /// statement that created it when it is a temporary.
    Drop(LocalId),
    If {
        condition: Place,
        then_block: Block,
        else_block: Option<Block>,
    },
    Loop {
        label: Option<Label>,
        body: Block,
    },
    /// The condition is a block because it is re-evaluated before every iteration, and
    /// evaluating it may need statements of its own. It assigns to `condition`.
    While {
        label: Option<Label>,
        condition_block: Block,
        condition: Place,
        body: Block,
    },
    Match {
        scrutinee: Place,
        arms: Vec<Arm>,
    },
    /// Never carries a value: lowering emits the assignment before it.
    Break {
        label: Option<Label>,
    },
    Continue {
        label: Option<Label>,
    },
    /// Never carries a value: the return place has already been assigned.
    Return,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Arm {
    pub pattern: Pattern,
    /// `if` guard, as a block assigning to `guard_condition`.
    pub guard: Option<Guard>,
    pub body: Block,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Guard {
    pub block: Block,
    pub condition: Place,
}

impl Statement {
    /// Visit every place this statement mentions, including those in nested blocks.
    pub fn for_each_place(&self, f: &mut impl FnMut(&Place)) {
        match self {
            Statement::Assign { place, value, .. } => {
                place.for_each_place(f);
                value.for_each_place(f);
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
            Statement::While {
                condition_block,
                condition,
                body,
                ..
            } => {
                condition_block.for_each_place(f);
                condition.for_each_place(f);
                body.for_each_place(f);
            }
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
            Statement::Break { .. } | Statement::Continue { .. } | Statement::Return => {}
        }
    }
}
