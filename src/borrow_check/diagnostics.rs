//! Borrow check errors.
//!
//! Polonius reports a node and a loan: the loan is live at the node, and the node does
//! something the loan forbids. Which message that is depends on what the node does and on
//! the kind of the loan. The last part of the story -- where the borrow is used afterwards,
//! which is why it is still live -- is found by walking on from the node.

use {
    crate::{
        Error, ErrorId, ErrorLevel, Result, bail,
        borrow_check::{
            cfg::{Cfg, NodeId, NodeKind},
            facts::{
                Access, AccessKind, Atoms, BodyFacts, Loan, LoanId, LoanKind, Origin, Point,
                Variable,
            },
            places::describe,
        },
        error::ResultCollector,
        execution::{Body, Place, Projection, Rvalue},
        scope_path::ScopePathComponent,
        type_::{Region, RegionVid},
    },
    polonius_engine::{Algorithm, Output},
    proc_macro2::Span,
    std::collections::{HashMap, HashSet, VecDeque},
};

/// Report the errors of a body that is known to have some.
pub fn report(cfg: &Cfg<'_>, body: &Body, facts: &BodyFacts) -> Result<()> {
    // Run again, this time keeping which regions hold which loans where: that is what says
    // where a borrow is used later.
    let output = Output::compute(&facts.facts, Algorithm::Naive, true);
    let mut errors: Vec<_> = output.errors.iter().collect();
    errors.sort_by_key(|(point, _)| **point);

    let mut collector = ResultCollector::new(ErrorLevel::Detailed, body.primary_span());
    let mut reported: Vec<(Span, Span)> = Vec::new();
    for (point, loans) in errors {
        let node = point.node();
        // One error per node: the loans it runs into are usually copies of one borrow.
        let found = loans.iter().copied().min().and_then(|loan| {
            let index = usize::from(loan);
            let access = facts.invalidations.get(&(node, index))?;
            Some((loan, &facts.loans[index], &facts.accesses[*access]))
        });
        let Some((id, loan, access)) = found else {
            bail!(
                ErrorLevel::Detailed,
                "borrow check error at node {node} has no access to blame"
            );
        };
        // A two-phase borrow accesses its place twice, where it is reserved and where it is
        // first used, and one conflict is one error.
        let spans = (access.span.clone(), loan.span.clone());
        if reported.contains(&spans) {
            continue;
        }
        reported.push(spans);
        let returned = returned_at(cfg, body, facts, &output, node, id);
        let later_use = later_use(cfg, facts, &output, node, id);
        collector.add(Err(describe_error(
            body,
            loan,
            access,
            returned.as_ref(),
            later_use.as_ref(),
        )));
    }

    // What is borrowed for one lifetime of the signature ended up borrowed for another,
    // and nothing says the first outlives the second.
    // A flow stays where it is from the node that makes it on, so the first node it is
    // seen at is the one to blame.
    let mut subset_errors: Vec<(Point, Origin, Origin)> = output
        .subset_errors
        .iter()
        .flat_map(|(point, pairs)| {
            pairs
                .iter()
                .map(|(longer, shorter)| (*point, *longer, *shorter))
        })
        .collect();
    subset_errors.sort();
    let is_static = |origin: &Origin| {
        let vid = RegionVid(usize::from(*origin) as u32);
        facts.universal.get(&vid) == Some(&Region::Static)
    };
    // `'static` first: it is the one that says the most.
    subset_errors.sort_by_key(|(point, _, shorter)| (*point, !is_static(shorter)));
    let mut reported_pairs: HashSet<(Origin, Origin)> = HashSet::new();
    let mut reported_spans: Vec<Span> = Vec::new();
    for (point, longer, shorter) in &subset_errors {
        // That is for whoever calls the closure to see to.
        if facts.requirement(*longer, *shorter).is_some() {
            continue;
        }
        if !reported_pairs.insert((*longer, *shorter)) {
            continue;
        }
        let kind = &cfg.nodes()[point.node().index()].kind;
        let span = kind.span().unwrap_or(body.primary_span());
        // One error per place in the source: what follows from a flow is a flow too.
        if reported_spans.contains(span) {
            continue;
        }
        reported_spans.push(span.clone());
        let name = |origin: &Origin| {
            let vid = RegionVid(usize::from(*origin) as u32);
            match facts.universal.get(&vid) {
                Some(Region::Static) => "'static".to_owned(),
                Some(Region::Param(parameter)) => format!("'{}", parameter.ident()),
                Some(Region::Anon(index)) => format!("'{}", index + 1),
                _ => "'_".to_owned(),
            }
        };
        // What a call returns going where it has to be `'static` is the fault of where it
        // goes. Otherwise it is an argument that the call wants for that long.
        let shorter_vid = RegionVid(usize::from(*shorter) as u32);
        let is_result = facts.results.contains(&(point.node(), shorter_vid));
        let (longer, shorter) = (name(longer), name(shorter));
        let is_call = matches!(
            kind,
            NodeKind::Assign {
                value: Rvalue::Call { .. },
                ..
            }
        );
        let error = if is_call && !is_result && shorter == "'static" {
            Error::new(
                ErrorId::BorrowedDataEscapes,
                span,
                "borrowed data escapes outside of function",
                format!("argument requires that `{longer}` must outlive `'static`"),
                ErrorLevel::Detailed,
            )
        } else {
            Error::new(
                ErrorId::LifetimeMayNotLiveLongEnough,
                span,
                "lifetime may not live long enough",
                format!("this requires that `{longer}` must outlive `{shorter}`"),
                ErrorLevel::Detailed,
            )
        };
        collector.add(Err(error));
    }
    collector.into()
}

/// If `loan` is still live at `node` because the body returns it, where the value that is
/// returned was written.
///
/// A returned value is in the return place, and what the return place borrows is borrowed
/// for a lifetime of the signature.
fn returned_at(
    cfg: &Cfg<'_>,
    body: &Body,
    facts: &BodyFacts,
    output: &Output<Atoms>,
    node: NodeId,
    loan: LoanId,
) -> Option<Span> {
    let return_place = body.locals().get_index_of(body.return_place())?;
    let held = output.origin_contains_loan_at.get(&Point::start(node))?;
    let is_returned = facts.regions[return_place].iter().any(|region| {
        facts.universal.contains_key(region)
            && held
                .get(&(*region).into())
                .is_some_and(|loans| loans.contains(&loan))
    });
    if !is_returned {
        return None;
    }

    // The nearest assignment of the return place on the way to `node`.
    let mut predecessors = vec![Vec::new(); cfg.nodes().len()];
    for (index, node) in cfg.nodes().iter().enumerate() {
        for successor in &node.successors {
            predecessors[successor.index()].push(NodeId::new(index));
        }
    }
    let mut queue = VecDeque::from([node]);
    let mut visited = HashSet::from([node]);
    while let Some(node) = queue.pop_front() {
        if let NodeKind::Assign { place, span, .. } = &cfg.nodes()[node.index()].kind
            && place.projections.is_empty()
            && place.local == *body.return_place()
        {
            return Some((*span).clone());
        }
        for predecessor in &predecessors[node.index()] {
            if visited.insert(*predecessor) {
                queue.push_back(*predecessor);
            }
        }
    }
    // Returned, though it is not clear from where: the borrow itself will have to do.
    Some(facts.loans[usize::from(loan)].span.clone())
}

/// What keeps a borrow alive after the node that runs into it.
enum LaterUse {
    /// A variable that holds the borrow is used here.
    Used(Span),
    /// The variable holds the borrow when its scope ends here, and its drop code runs.
    Dropped(Variable, Span),
}

/// Where the borrow behind `loan` is used after `from`: the nearest node that uses a variable
/// the loan has reached.
///
/// The loan itself cannot be followed past `from`, since the node that runs into it is often
/// the one that ends it. What is followed is the regions that hold it there, and the regions
/// those flow into on the way.
fn later_use(
    cfg: &Cfg<'_>,
    facts: &BodyFacts,
    output: &Output<Atoms>,
    from: NodeId,
    loan: LoanId,
) -> Option<LaterUse> {
    let mut holders: HashSet<Origin> = output
        .origin_contains_loan_at
        .get(&Point::start(from))
        .into_iter()
        .flatten()
        .filter(|(_, loans)| loans.contains(&loan))
        .map(|(origin, _)| *origin)
        .collect();
    let mut flows: HashMap<Point, Vec<(Origin, Origin)>> = HashMap::new();
    for (longer, shorter, point) in &facts.facts.subset_base {
        flows.entry(*point).or_default().push((*longer, *shorter));
    }

    let mut queue: VecDeque<NodeId> = cfg.nodes()[from.index()]
        .successors
        .iter()
        .copied()
        .collect();
    let mut visited: HashSet<NodeId> = queue.iter().copied().collect();
    while let Some(node) = queue.pop_front() {
        let holds_loan = |variable: &Variable| {
            facts.regions[usize::from(*variable)]
                .iter()
                .any(|region| holders.contains(&(*region).into()))
        };
        for (variable, span) in &facts.uses[node.index()] {
            if holds_loan(variable) {
                return Some(LaterUse::Used(span.clone()));
            }
        }
        for (variable, span) in &facts.drops[node.index()] {
            if holds_loan(variable) {
                return Some(LaterUse::Dropped(*variable, span.clone()));
            }
        }
        if let Some(flows) = flows.get(&Point::mid(node)) {
            // A node makes a handful of flows at most, and one may feed another.
            for _ in 0..flows.len() {
                for (longer, shorter) in flows {
                    if holders.contains(longer) {
                        holders.insert(*shorter);
                    }
                }
            }
        }
        for successor in &cfg.nodes()[node.index()].successors {
            if visited.insert(*successor) {
                queue.push_back(*successor);
            }
        }
    }
    None
}

/// The error for a value that is returned while it borrows something the body owns.
fn describe_returned(body: &Body, loan: &Loan, borrowed: &str, returned: &Span) -> Error {
    let local = &loan.place.local;
    let owner = if body.is_generated(local) {
        "temporary value".to_owned()
    } else if body.arguments().contains(local) {
        format!("function parameter `{}`", local.ident())
    } else {
        format!("local variable `{}`", local.ident())
    };
    // What is returned is the borrow itself, or something that holds it.
    if *returned == loan.span {
        Error::new(
            ErrorId::ReturnsLocalReference,
            returned,
            format!("cannot return reference to {owner}"),
            "returns a reference to data owned by the current function",
            ErrorLevel::Detailed,
        )
    } else {
        Error::new(
            ErrorId::ReturnsLocalReference,
            returned,
            format!("cannot return value referencing {owner}"),
            "returns a value referencing data owned by the current function",
            ErrorLevel::Detailed,
        )
        .with_detail(&loan.span, format!("{borrowed} is borrowed here"))
    }
}

/// A place in a message: its name in backticks, or `value` for one the source has no name
/// for.
fn named(place: Option<&String>) -> String {
    match place {
        Some(place) => format!("`{place}`"),
        None => "value".to_owned(),
    }
}

/// What two places have in common, if they go on from it in different ways.
fn shared_prefix(first: &Place, second: &Place) -> Option<Place> {
    let length = first
        .projections
        .iter()
        .zip(&second.projections)
        .take_while(|(first, second)| first == second)
        .count();
    if length == first.projections.len() || length == second.projections.len() {
        return None;
    }
    let mut prefix = Place::local(first.local.clone());
    for projection in &first.projections[..length] {
        prefix = prefix.project(projection.clone());
    }
    Some(prefix)
}

fn describe_error(
    body: &Body,
    loan: &Loan,
    access: &Access,
    returned: Option<&Span>,
    later_use: Option<&LaterUse>,
) -> Error {
    let accessed = describe(&access.place, body);
    let accessed = named(accessed.as_ref());
    let borrowed = describe(&loan.place, body);
    let borrowed = named(borrowed.as_ref());
    // Two places that part ways and still overlap are two fields of a union. What is
    // borrowed twice is then the union, through one field and the other.
    let union = shared_prefix(&loan.place, &access.place);
    let (accessed, via_accessed, via_borrowed) = match &union {
        Some(union) => (
            named(describe(union, body).as_ref()),
            format!(" (via {accessed})"),
            format!(" (via {borrowed})"),
        ),
        None => (accessed, String::new(), String::new()),
    };
    let is_mutable_loan = loan.kind != LoanKind::Shared;
    let level = ErrorLevel::Detailed;
    let mut later_use_label = "borrow later used here";

    if access.kind == AccessKind::StorageDeadOrDrop
        && let Some(returned) = returned
    {
        return describe_returned(body, loan, &borrowed, returned);
    }
    let error = match access.kind {
        AccessKind::StorageDeadOrDrop => {
            // What is behind a reference is not gone with the value. It is drop code that
            // goes there.
            let is_behind_reference = loan
                .place
                .projections
                .iter()
                .any(|projection| matches!(projection, Projection::Deref));
            if is_behind_reference {
                Error::new(
                    ErrorId::BorrowInUseWhenDestructorRuns,
                    &loan.span,
                    "borrow may still be in use when destructor runs",
                    "borrowed here",
                    level,
                )
                .with_detail(
                    &access.span,
                    format!(
                        "here, drop of {accessed} needs exclusive access to {borrowed}, \
                         because its type implements the `Drop` trait"
                    ),
                )
            } else if body.is_generated(&loan.place.local) {
                Error::new(
                    ErrorId::TemporaryDroppedWhileBorrowed,
                    &loan.span,
                    "temporary value dropped while borrowed",
                    "creates a temporary value which is freed while still in use",
                    level,
                )
                .with_detail(
                    &access.span,
                    "temporary value is freed at the end of this statement",
                )
            } else {
                Error::new(
                    ErrorId::DoesNotLiveLongEnough,
                    &loan.span,
                    format!("{borrowed} does not live long enough"),
                    "borrowed value does not live long enough",
                    level,
                )
                .with_detail(
                    &access.span,
                    format!("{accessed} dropped here while still borrowed"),
                )
            }
        }
        AccessKind::Assign => Error::new(
            ErrorId::AssignWhileBorrowed,
            &access.span,
            format!("cannot assign to {accessed} because it is borrowed"),
            format!("{accessed} is assigned to here but it was already borrowed"),
            level,
        )
        .with_detail(&loan.span, format!("{borrowed} is borrowed here")),
        AccessKind::Move => Error::new(
            ErrorId::MoveWhileBorrowed,
            &access.span,
            format!("cannot move out of {accessed} because it is borrowed"),
            format!("move out of {accessed} occurs here"),
            level,
        )
        .with_detail(&loan.span, format!("borrow of {borrowed} occurs here")),
        AccessKind::Copy => Error::new(
            ErrorId::UseWhileBorrowed,
            &access.span,
            format!("cannot use {accessed} because it was mutably borrowed"),
            format!("use of borrowed {borrowed}"),
            level,
        )
        .with_detail(&loan.span, format!("{borrowed} is borrowed here")),
        AccessKind::SharedBorrow => {
            later_use_label = "mutable borrow later used here";
            Error::new(
                ErrorId::ConflictingBorrow,
                &access.span,
                format!(
                    "cannot borrow {accessed}{via_accessed} as immutable because it is also \
                     borrowed as mutable{via_borrowed}"
                ),
                "immutable borrow occurs here",
                level,
            )
            .with_detail(&loan.span, "mutable borrow occurs here")
        }
        AccessKind::MutBorrow => {
            if is_mutable_loan {
                later_use_label = "first borrow later used here";
                Error::new(
                    ErrorId::MutableBorrowTwice,
                    &access.span,
                    format!(
                        "cannot borrow {accessed}{via_accessed} as mutable more than once at \
                         a time"
                    ),
                    "second mutable borrow occurs here",
                    level,
                )
                .with_detail(&loan.span, "first mutable borrow occurs here")
            } else {
                later_use_label = "immutable borrow later used here";
                Error::new(
                    ErrorId::ConflictingBorrow,
                    &access.span,
                    format!(
                        "cannot borrow {accessed}{via_accessed} as mutable because it is also \
                         borrowed as immutable{via_borrowed}"
                    ),
                    "mutable borrow occurs here",
                    level,
                )
                .with_detail(&loan.span, "immutable borrow occurs here")
            }
        }
    };
    match later_use {
        Some(LaterUse::Used(span)) => error.with_detail(span, later_use_label),
        Some(LaterUse::Dropped(variable, span)) => {
            let dropped = body
                .locals()
                .get_index(usize::from(*variable))
                .map(|(local, decl)| {
                    let type_ = &decl.type_;
                    let name = match body.is_generated(local) {
                        true => "a temporary".to_owned(),
                        false => format!("`{}`", local.ident()),
                    };
                    let path = type_.type_scope_path();
                    let type_name = match path.as_ref().and_then(|path| path.last()) {
                        Some(ScopePathComponent::Type(name)) => name.to_string(),
                        _ => type_.to_string(),
                    };
                    format!(
                        ", when {name} is dropped and runs the `Drop` code for type `{type_name}`"
                    )
                })
                .unwrap_or_default();
            let label = later_use_label.replace("later used here", "might be used here");
            error.with_detail(span, format!("{label}{dropped}"))
        }
        None => error,
    }
}
