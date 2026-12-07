//! The control-flow graph of a lowered body.
//!
//! A lowered body is a tree: `if`, `loop` and `match` carry the blocks they guard, and a scope
//! drops its locals when it ends, whichever way it is left. The borrow checker needs every
//! step and every path between steps spelled out, so this flattens the tree into nodes that
//! each do one thing, joined by edges.
//!
//! What makes that more than a walk is the drops. A `break` out of three scopes runs the
//! drops of all three on the way, so each jump gets a chain of drops of its own, for exactly
//! the scopes it leaves. [`execute`](crate::execution) is the specification: a scope here
//! drops the same locals in the same order as it does there.
//!
//! A path that execution cannot take must not be an edge here, since the checker would
//! report a conflict along it. A path that is missing only costs an error that goes
//! unreported.

use {
    crate::{
        ErrorLevel, Result,
        error::unsupported,
        execution::{
            Arm, Block, Body, BodyDisplay, Operand, Place, Rvalue, Statement, WrittenType,
        },
        type_::Type,
        type_check::{Label, LocalId, Pattern},
    },
    proc_macro2::Span,
    std::{
        fmt::{self, Display},
        mem,
    },
};

/// The position of a node in [`Cfg::nodes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(u32);

impl NodeId {
    pub fn new(index: usize) -> Self {
        Self(index as u32)
    }

    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// One step of a body, and the steps that may follow it.
#[derive(Debug)]
pub struct Node<'a> {
    pub kind: NodeKind<'a>,
    pub successors: Vec<NodeId>,
}

/// What a node does.
///
/// The spans are for diagnostics: where the thing the node does is in the source.
#[derive(Debug)]
pub enum NodeKind<'a> {
    /// Where the body starts: the arguments have their values and nothing else has one.
    Entry,
    /// [`Statement::Assign`]: drop what `place` held, then write `value` into it.
    ///
    /// A call that returns `!` has no successors.
    Assign {
        place: &'a Place,
        value: &'a Rvalue,
        span: &'a Span,
    },
    /// [`Statement::Ascribe`]: the value in `place` is of the type that is written.
    /// Doesn't affect execution, only used for borrow check.
    Ascribe {
        place: &'a Place,
        type_: &'a WrittenType,
    },
    /// Read the condition of an `if` and go one way or the other.
    Branch(&'a Operand),
    /// What a `match` or a `let` matches on, before any of its patterns is tried. Nothing is
    /// read yet: that is up to the patterns.
    Inspect(&'a Operand),
    /// A pattern matched `source`, and its bindings get their values.
    Bind {
        pattern: &'a Pattern,
        source: &'a Operand,
    },
    /// Read the result of a match guard, and go on to the arm's body or to the arms that
    /// are left.
    Guard(&'a Operand),
    /// Run the drop code of a local, if it still holds a value.
    Drop { local: LocalId, scope_end: &'a Span },
    /// The local's storage is gone: nothing may refer to it any more.
    StorageDead { local: LocalId, scope_end: &'a Span },
    /// The top of a loop, where the end of its body and every `continue` lead back to.
    LoopHead,
    /// Leave the body. Has no successors.
    Return { span: &'a Span },
}

impl NodeKind<'_> {
    /// Where the node is in the source, if it is anywhere.
    pub fn span(&self) -> Option<&Span> {
        match self {
            NodeKind::Entry | NodeKind::LoopHead => None,
            NodeKind::Assign { span, .. } | NodeKind::Return { span } => Some(span),
            NodeKind::Branch(operand) | NodeKind::Inspect(operand) | NodeKind::Guard(operand) => {
                Some(&operand.span)
            }
            NodeKind::Ascribe { type_, .. } => Some(&type_.span),
            NodeKind::Bind { source, .. } => Some(&source.span),
            NodeKind::Drop { scope_end, .. } | NodeKind::StorageDead { scope_end, .. } => {
                Some(scope_end)
            }
        }
    }
}

/// The control-flow graph of one body.
pub struct Cfg<'a> {
    body: &'a Body,
    nodes: Vec<Node<'a>>,
}

impl<'a> Cfg<'a> {
    pub fn build(body: &'a Body) -> Result<Self> {
        let mut builder = Builder {
            body,
            nodes: Vec::new(),
            open: Vec::new(),
            scopes: Vec::new(),
            targets: Vec::new(),
        };
        let entry = builder.new_node(NodeKind::Entry);
        builder.open.push(entry);
        builder.block(body.block())?;
        if builder.is_reachable() {
            builder.push(NodeKind::Return {
                span: &body.block().scope_end,
            });
        }
        Ok(Self {
            body,
            nodes: builder.nodes,
        })
    }

    /// The nodes, the first being the entry. Every node can be reached from it.
    pub fn nodes(&self) -> &[Node<'a>] {
        &self.nodes
    }

    /// Render one node per line, as `id: what it does -> successors`. For debugging and for
    /// snapshot tests.
    pub fn display(&self) -> CfgDisplay<'_> {
        CfgDisplay {
            cfg: self,
            body: self.body.display(),
        }
    }
}

/// The locals a scope drops when it is left.
struct Scope<'a> {
    /// In the order they are dropped.
    locals: Vec<LocalId>,
    end: &'a Span,
}

/// Something a `break` or a `continue` can aim at.
struct Target<'a> {
    label: Option<&'a Label>,
    /// The head of a loop. A labeled block has none: it cannot be continued.
    loop_head: Option<NodeId>,
    /// How many scopes enclose the target. A jump to it leaves every scope beyond these.
    scope_count: usize,
    /// The ends of the paths that broke out, which carry on after the target.
    breaks: Vec<NodeId>,
}

impl Target<'_> {
    /// Whether a jump with `label` aims at this target.
    ///
    /// An unlabelled jump takes the innermost loop and passes through labeled blocks.
    fn catches(&self, label: Option<&Label>) -> bool {
        match label {
            None => self.loop_head.is_some(),
            Some(label) => self.label == Some(label),
        }
    }
}

struct Builder<'a> {
    body: &'a Body,
    nodes: Vec<Node<'a>>,
    /// The nodes whose successor is whatever comes next. More than one where paths join, and
    /// none where the code being walked cannot be reached.
    open: Vec<NodeId>,
    scopes: Vec<Scope<'a>>,
    targets: Vec<Target<'a>>,
}

impl<'a> Builder<'a> {
    fn is_reachable(&self) -> bool {
        !self.open.is_empty()
    }

    fn new_node(&mut self, kind: NodeKind<'a>) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node {
            kind,
            successors: Vec::new(),
        });
        id
    }

    fn connect_open_to(&mut self, target: NodeId) {
        for node in mem::take(&mut self.open) {
            self.nodes[node.index()].successors.push(target);
        }
    }

    /// Add a node after the open ones, and make it the only open one.
    fn push(&mut self, kind: NodeKind<'a>) -> NodeId {
        let id = self.new_node(kind);
        self.connect_open_to(id);
        self.open.push(id);
        id
    }

    fn block(&mut self, block: &'a Block) -> Result<()> {
        self.scoped(&block.statements, &block.temporaries, &block.scope_end)
    }

    /// Statements followed by the drop of `temporaries`, last declared first.
    fn scoped(
        &mut self,
        statements: &'a [Statement],
        temporaries: &'a [LocalId],
        scope_end: &'a Span,
    ) -> Result<()> {
        self.scopes.push(Scope {
            locals: temporaries.iter().rev().cloned().collect(),
            end: scope_end,
        });
        for statement in statements {
            // What follows a jump or a call that never returns does not run.
            if !self.is_reachable() {
                break;
            }
            self.statement(statement)?;
        }
        self.leave_scopes(self.scopes.len() - 1, true);
        self.scopes.pop();
        Ok(())
    }

    /// Add what leaving every scope beyond the first `scope_count` does, innermost first.
    ///
    /// The scopes stay: a jump leaves them on its own path only. Without `with_drops` the
    /// locals just stop existing, which is what a failed match guard does to the bindings
    /// of its arm.
    fn leave_scopes(&mut self, scope_count: usize, with_drops: bool) {
        if !self.is_reachable() {
            return;
        }
        for index in (scope_count..self.scopes.len()).rev() {
            let scope_end = self.scopes[index].end;
            for local in self.scopes[index].locals.clone() {
                if with_drops {
                    self.push(NodeKind::Drop {
                        local: local.clone(),
                        scope_end,
                    });
                }
                // The caller owns the storage of the arguments and of the result.
                if self.body.arguments().contains(&local) || local == *self.body.return_place() {
                    continue;
                }
                self.push(NodeKind::StorageDead { local, scope_end });
            }
        }
    }

    fn target(&self, label: Option<&Label>, span: &Span) -> Result<usize> {
        self.targets
            .iter()
            .rposition(|target| target.catches(label))
            .ok_or_else(|| {
                unsupported(
                    span,
                    "borrow check of a jump with no target",
                    ErrorLevel::Detailed,
                )
            })
    }

    fn statement(&mut self, statement: &'a Statement) -> Result<()> {
        match statement {
            Statement::Assign { place, value, span } => {
                self.push(NodeKind::Assign { place, value, span });
                if self.diverges(place, value) {
                    self.open.clear();
                }
            }
            Statement::Ascribe { place, type_ } => {
                self.push(NodeKind::Ascribe { place, type_ });
            }
            Statement::Bind {
                pattern,
                source,
                else_block,
            } => {
                self.push(NodeKind::Inspect(source));
                let inspected = self.open.clone();
                self.push(NodeKind::Bind { pattern, source });
                if let Some(else_block) = else_block {
                    let matched = mem::replace(&mut self.open, inspected);
                    self.block(else_block)?;
                    // The `else` of a `let ... else` has to diverge.
                    self.open = matched;
                }
            }
            Statement::If {
                condition,
                then_block,
                else_block,
            } => {
                self.push(NodeKind::Branch(condition));
                let inspected = self.open.clone();
                self.block(then_block)?;
                let after_then = mem::replace(&mut self.open, inspected);
                if let Some(else_block) = else_block {
                    self.block(else_block)?;
                }
                self.open.extend(after_then);
            }
            Statement::Loop { label, body } => {
                let head = self.push(NodeKind::LoopHead);
                self.targets.push(Target {
                    label: label.as_ref(),
                    loop_head: Some(head),
                    scope_count: self.scopes.len(),
                    breaks: Vec::new(),
                });
                self.block(body)?;
                self.connect_open_to(head);
                self.open = self.targets.pop().map(|v| v.breaks).unwrap_or_default();
            }
            Statement::LabeledBlock { label, body } => {
                self.targets.push(Target {
                    label: Some(label),
                    loop_head: None,
                    scope_count: self.scopes.len(),
                    breaks: Vec::new(),
                });
                self.block(body)?;
                let breaks = self.targets.pop().map(|v| v.breaks).unwrap_or_default();
                self.open.extend(breaks);
            }
            Statement::Match { scrutinee, arms } => self.match_(scrutinee, arms)?,
            Statement::Break { label, span } => {
                let target = self.target(label.as_ref(), span)?;
                self.leave_scopes(self.targets[target].scope_count, true);
                let open = mem::take(&mut self.open);
                self.targets[target].breaks.extend(open);
            }
            Statement::Continue { label, span } => {
                let target = self.target(label.as_ref(), span)?;
                let Some(head) = self.targets[target].loop_head else {
                    return Err(unsupported(
                        span,
                        "borrow check of a `continue` aimed at a block",
                        ErrorLevel::Detailed,
                    ));
                };
                self.leave_scopes(self.targets[target].scope_count, true);
                self.connect_open_to(head);
            }
            Statement::Return { span } => {
                self.leave_scopes(0, true);
                self.push(NodeKind::Return { span });
                self.open.clear();
            }
            Statement::TemporaryFrame {
                statements,
                temporaries,
                scope_end,
            } => self.scoped(statements, temporaries, scope_end)?,
        }
        Ok(())
    }

    fn match_(&mut self, scrutinee: &'a Operand, arms: &'a [Arm]) -> Result<()> {
        self.push(NodeKind::Inspect(scrutinee));
        // Where an arm is tried from: the scrutinee, and every earlier guard that failed.
        let mut untested = self.open.clone();
        let mut finished = Vec::new();
        for arm in arms {
            self.open = untested.clone();
            self.push(NodeKind::Bind {
                pattern: &arm.pattern,
                source: scrutinee,
            });
            // The bindings outlive the arm's body, and are dropped in the order the pattern
            // names them.
            let mut bindings = Vec::new();
            arm.pattern
                .for_each_binding(&mut |local| bindings.push(local.clone()));
            self.scopes.push(Scope {
                locals: bindings,
                end: &arm.body.scope_end,
            });
            if let Some(guard) = &arm.guard {
                self.block(&guard.block)?;
                if self.is_reachable() {
                    let guard = self.push(NodeKind::Guard(&guard.condition));
                    self.leave_scopes(self.scopes.len() - 1, false);
                    untested.append(&mut self.open);
                    self.open.push(guard);
                }
            }
            if self.is_reachable() {
                self.block(&arm.body)?;
            }
            self.leave_scopes(self.scopes.len() - 1, true);
            self.scopes.pop();
            finished.append(&mut self.open);
        }
        // A match is exhaustive, so a value that no arm took does not exist.
        self.open = finished;
        Ok(())
    }

    /// Whether an assignment never completes: a call of a function that returns `!`.
    fn diverges(&self, place: &Place, value: &Rvalue) -> bool {
        matches!(value, Rvalue::Call { .. })
            && place.projections.is_empty()
            && matches!(self.body.local_type(&place.local), Some(Type::Never))
    }
}

pub struct CfgDisplay<'a> {
    cfg: &'a Cfg<'a>,
    body: BodyDisplay<'a>,
}

impl Display for CfgDisplay<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, node) in self.cfg.nodes.iter().enumerate() {
            write!(f, "{index}: ")?;
            match &node.kind {
                NodeKind::Entry => write!(f, "entry")?,
                NodeKind::Assign { place, value, .. } => write!(
                    f,
                    "{} = {}",
                    self.body.place(place),
                    self.body.rvalue(value)
                )?,
                NodeKind::Ascribe { place, type_ } => {
                    write!(f, "ascribe {}: {}", self.body.place(place), type_.type_)?
                }
                NodeKind::Branch(operand) => {
                    write!(f, "branch {}", self.body.place(&operand.place))?
                }
                NodeKind::Inspect(operand) => {
                    write!(f, "inspect {}", self.body.place(&operand.place))?
                }
                NodeKind::Bind { pattern, source } => write!(
                    f,
                    "bind {} = {}",
                    self.body.pattern(pattern),
                    self.body.place(&source.place)
                )?,
                NodeKind::Guard(operand) => write!(f, "guard {}", self.body.place(&operand.place))?,
                NodeKind::Drop { local, .. } => write!(f, "drop {}", self.body.name(local))?,
                NodeKind::StorageDead { local, .. } => {
                    write!(f, "storage_dead {}", self.body.name(local))?
                }
                NodeKind::LoopHead => write!(f, "loop")?,
                NodeKind::Return { .. } => write!(f, "return")?,
            }
            for (position, successor) in node.successors.iter().enumerate() {
                let separator = if position == 0 { " -> " } else { ", " };
                write!(f, "{separator}{successor}")?;
            }
            writeln!(f)?;
        }
        Ok(())
    }
}
