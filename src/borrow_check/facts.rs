//! Turning a body into the facts Polonius works on.
//!
//! Polonius knows nothing about Rust. It is told where each loan is made and into which
//! region, how regions flow into each other, which variables are used and overwritten
//! where, and at which points an access is one that a loan of a given place forbids. From
//! that it works out which of those points a forbidden loan is still live at.
//!
//! Every node of the graph is two points: the start, where the node's accesses are checked
//! against the loans that reach it, and the middle, where what the node does takes effect --
//! its loans are made, its regions flow, its variables are used and overwritten.
//!
//! Two kinds of facts are not the same to get wrong. A loan, a flow between regions, an
//! access or a use that is left out can only lose an error. A loan that is not ended where
//! its place is overwritten, or a variable that is not marked as overwritten, makes one up.
//! So wherever something is not modelled, what is left out is of the first kind.

use {
    crate::{
        ErrorLevel, Result, bail,
        borrow_check::{
            cfg::{Cfg, NodeId, NodeKind},
            places::{Depth, PlaceTypes, places_conflict},
            regions::{Instantiate, RegionVids, Variance, region_of, regions_in, relate},
        },
        definitions::{FunctionDefinition, Knowns, Parameter, ParameterValue, Parameters},
        execution::{AggregateKind, Body, BorrowKind, Callee, Operand, Place, Projection, Rvalue},
        infer::TypeMap,
        packages::Definitions,
        type_::{FnType, Region, RegionVid, Type},
        type_check::{LocalId, Pattern},
    },
    indexmap::IndexMap,
    polonius_engine::{AllFacts, Atom, FactTypes},
    proc_macro2::Span,
    std::collections::{HashMap, HashSet},
};

macro_rules! atom {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(usize);

        impl From<usize> for $name {
            fn from(index: usize) -> Self {
                Self(index)
            }
        }

        impl From<$name> for usize {
            fn from(atom: $name) -> usize {
                atom.0
            }
        }

        impl Atom for $name {
            fn index(self) -> usize {
                self.0
            }
        }
    };
}

atom!(Origin);
atom!(LoanId);
atom!(Point);
atom!(Variable);
atom!(Path);

impl Point {
    /// Where the accesses of `node` are checked.
    pub fn start(node: NodeId) -> Self {
        Self(node.index() * 2)
    }

    /// Where what `node` does takes effect.
    pub fn mid(node: NodeId) -> Self {
        Self(node.index() * 2 + 1)
    }

    pub fn node(self) -> NodeId {
        NodeId::new(self.0 / 2)
    }
}

impl From<RegionVid> for Origin {
    fn from(vid: RegionVid) -> Self {
        Self(vid.0 as usize)
    }
}

/// The types Polonius is run with.
#[derive(Debug, Clone, Copy)]
pub struct Atoms;

impl FactTypes for Atoms {
    type Origin = Origin;
    type Loan = LoanId;
    type Point = Point;
    type Variable = Variable;
    type Path = Path;
}

/// A borrow of a place.
pub struct Loan {
    pub place: Place,
    pub kind: LoanKind,
    pub origin: RegionVid,
    /// The borrow in the source.
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoanKind {
    Shared,
    Mut,
    /// A two-phase `&mut` before the reference is used: the place can still be read. From the
    /// use on, a second loan of the same place, a [`LoanKind::Mut`] one, stands for it.
    Reserved,
}

/// Something a node does to a place that a loan may forbid.
pub struct Access {
    pub place: Place,
    pub depth: Depth,
    pub kind: AccessKind,
    pub span: Span,
    pub node: NodeId,
    /// The loan this access is the first use of, which does not forbid it.
    activates: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessKind {
    Copy,
    Move,
    SharedBorrow,
    MutBorrow,
    Assign,
    StorageDead,
}

impl AccessKind {
    /// Whether a shared loan forbids the access.
    fn is_write(self) -> bool {
        match self {
            AccessKind::Copy | AccessKind::SharedBorrow => false,
            AccessKind::Move
            | AccessKind::MutBorrow
            | AccessKind::Assign
            | AccessKind::StorageDead => true,
        }
    }
}

/// Everything collected from one body.
pub struct BodyFacts {
    pub facts: AllFacts<Atoms>,
    pub loans: Vec<Loan>,
    pub accesses: Vec<Access>,
    /// The access that a loan forbids at a node, as a position in `accesses`. This is what
    /// an error Polonius reports, which is a node and a loan, is about.
    pub invalidations: HashMap<(NodeId, usize), usize>,
    /// The variables each node uses, with where in the source it does.
    pub uses: Vec<Vec<(Variable, Span)>>,
    /// The regions in the type of each variable.
    pub regions: Vec<Vec<RegionVid>>,
    /// The regions that outlive the body: the lifetimes of its signature, and `'static`.
    pub universal: HashSet<RegionVid>,
}

pub fn collect(
    cfg: &Cfg<'_>,
    body: &Body,
    knowns: &Knowns,
    signature: Option<&FnType>,
    definitions: Definitions<'_>,
) -> Result<BodyFacts> {
    let mut vids = RegionVids::default();
    let mut locals: IndexMap<LocalId, Type> = body
        .locals()
        .iter()
        .map(|(local, type_)| (local.clone(), vids.renumber(type_)))
        .collect();
    // The lifetimes of the signature are not the body's to choose: whatever is borrowed for
    // one of them stays borrowed after the body returns. `'static` is one of them in any
    // body.
    let mut universal = HashMap::from([(Region::Static, vids.fresh())]);
    if let Some(signature) = signature {
        if signature.arguments().len() != body.arguments().len() {
            bail!(
                ErrorLevel::Detailed,
                "function is declared with {} arguments, but its body has {}",
                signature.arguments().len(),
                body.arguments().len()
            );
        }
        let declared = body
            .arguments()
            .iter()
            .zip(signature.arguments())
            .chain([(body.return_place(), signature.return_type())]);
        for (local, declared) in declared {
            // The local is what the signature says it is, lifetimes aside. If not,
            // something resolved the type further, and the local keeps regions of its own.
            if body.local_type(local) != Some(declared) {
                continue;
            }
            let type_ = Instantiate {
                vids: &mut vids,
                named: &mut universal,
                arguments: &HashMap::new(),
            }
            .map_type(declared);
            locals.insert(local.clone(), type_);
        }
    }
    let static_region = universal[&Region::Static];
    let universal: HashSet<RegionVid> = universal.into_values().collect();
    let mut collector = Collector {
        body,
        knowns,
        types: PlaceTypes {
            locals,
            definitions,
        },
        vids,
        static_region,
        facts: AllFacts {
            universal_region: universal.iter().map(|region| (*region).into()).collect(),
            ..AllFacts::default()
        },
        universal,
        loans: Vec::new(),
        accesses: Vec::new(),
        uses: vec![Vec::new(); cfg.nodes().len()],
        overwrites: HashMap::new(),
        two_phase: Vec::new(),
        promoted: promoted_temporaries(cfg, body),
    };
    for (index, node) in cfg.nodes().iter().enumerate() {
        let id = NodeId::new(index);
        collector
            .facts
            .cfg_edge
            .push((Point::start(id), Point::mid(id)));
        for successor in &node.successors {
            collector
                .facts
                .cfg_edge
                .push((Point::mid(id), Point::start(*successor)));
        }
        collector.node(id, &node.kind);
    }
    Ok(collector.finish())
}

struct Collector<'a> {
    body: &'a Body,
    knowns: &'a Knowns,
    types: PlaceTypes<'a>,
    vids: RegionVids,
    /// The number of the `'static` region.
    static_region: RegionVid,
    universal: HashSet<RegionVid>,
    facts: AllFacts<Atoms>,
    loans: Vec<Loan>,
    accesses: Vec<Access>,
    uses: Vec<Vec<(Variable, Span)>>,
    /// The nodes after which a local no longer holds what it held: it is assigned as a whole,
    /// or its storage is gone. A loan of the local or of something reached through it ends
    /// there.
    overwrites: HashMap<LocalId, Vec<NodeId>>,
    /// The loans made as two-phase, with the temporary the reference went to.
    two_phase: Vec<(usize, LocalId)>,
    /// See [`promoted_temporaries`].
    promoted: HashSet<LocalId>,
}

impl Collector<'_> {
    fn node(&mut self, id: NodeId, kind: &NodeKind<'_>) {
        match kind {
            // The arguments go away with the call. Nothing else is left to go: every other
            // local was dealt with on the way here.
            NodeKind::Return { span } => {
                for argument in self.body.arguments() {
                    self.access(
                        id,
                        &Place::local(argument.clone()),
                        Depth::Shallow,
                        AccessKind::StorageDead,
                        span,
                    );
                }
            }
            NodeKind::Entry
            | NodeKind::LoopHead
            // Not an access yet: that takes knowing which locals have drop code to run.
            | NodeKind::Drop { .. } => {}
            NodeKind::Assign { place, value, span } => {
                self.rvalue(id, place, value);
                self.write(id, place, span);
            }
            NodeKind::Branch(operand) | NodeKind::Guard(operand) => self.read(id, operand),
            NodeKind::Inspect(operand) => self.use_place(id, &operand.place, &operand.span),
            NodeKind::Bind { pattern, source } => self.bind(id, pattern, source),
            NodeKind::StorageDead { local, scope_end } => {
                // What `rustc` puts in a static never goes away.
                if self.promoted.contains(local) {
                    return;
                }
                self.access(
                    id,
                    &Place::local(local.clone()),
                    Depth::Shallow,
                    AccessKind::StorageDead,
                    scope_end,
                );
                self.overwrites.entry(local.clone()).or_default().push(id);
            }
        }
    }

    fn variable(&self, local: &LocalId) -> Option<Variable> {
        self.body.locals().get_index_of(local).map(Variable)
    }

    fn use_place(&mut self, id: NodeId, place: &Place, span: &Span) {
        if let Some(variable) = self.variable(&place.local) {
            self.uses[id.index()].push((variable, span.clone()));
        }
    }

    /// The local gets a new value as a whole.
    fn define(&mut self, id: NodeId, local: &LocalId) {
        if let Some(variable) = self.variable(local) {
            self.facts.var_defined_at.push((variable, Point::mid(id)));
        }
        self.overwrites.entry(local.clone()).or_default().push(id);
    }

    fn access(&mut self, id: NodeId, place: &Place, depth: Depth, kind: AccessKind, span: &Span) {
        // What a raw pointer leads to is not the checker's business.
        if self.is_behind_raw_pointer(place) {
            return;
        }
        self.accesses.push(Access {
            place: place.clone(),
            depth,
            kind,
            span: span.clone(),
            node: id,
            activates: None,
        });
    }

    fn is_behind_raw_pointer(&self, place: &Place) -> bool {
        place
            .projections
            .iter()
            .enumerate()
            .any(|(index, projection)| {
                matches!(projection, Projection::Deref)
                    && matches!(self.types.of_prefix(place, index), Some(Type::Pointer(_)))
            })
    }

    /// Whether a value of `type_` is copied when it is read. `known` is what lowering
    /// decided, which is right unless the answer takes the bounds of the body.
    fn is_copy(&self, type_: &Type, known: bool) -> bool {
        known || (!self.knowns.is_empty() && self.types.definitions.is_copy(type_, self.knowns))
    }

    /// An operand is read: copied, or moved out of its place.
    fn read(&mut self, id: NodeId, operand: &Operand) {
        self.use_place(id, &operand.place, &operand.span);
        let kind = if self.is_copy(&operand.type_, operand.is_copy) {
            AccessKind::Copy
        } else {
            AccessKind::Move
        };
        self.access(id, &operand.place, Depth::Deep, kind, &operand.span);
    }

    /// A place is assigned.
    fn write(&mut self, id: NodeId, place: &Place, span: &Span) {
        if place.projections.is_empty() {
            self.define(id, &place.local);
        } else {
            // Writing a part of a local needs the rest of it, and whatever leads there.
            self.use_place(id, place, span);
        }
        self.access(id, place, Depth::Shallow, AccessKind::Assign, span);
    }

    /// What computing `value` reads and borrows, and how regions flow from it into
    /// `destination`.
    fn rvalue(&mut self, id: NodeId, destination: &Place, value: &Rvalue) {
        let destination_type = self.types.of_place(destination);
        match value {
            Rvalue::Place(operand) | Rvalue::Cast { operand, .. } => {
                self.read(id, operand);
                self.flow(id, &operand.place, destination_type.as_ref());
            }
            Rvalue::Ref { place, kind, span } => {
                self.use_place(id, &place.place, span);
                let reserved_for = match kind {
                    BorrowKind::Mut { two_phase: true } if destination.projections.is_empty() => {
                        Some(&destination.local)
                    }
                    _ => None,
                };
                match kind {
                    // A raw pointer is not tracked, but taking it is still an access.
                    BorrowKind::RawConst => self.access(
                        id,
                        &place.place,
                        Depth::Deep,
                        AccessKind::SharedBorrow,
                        span,
                    ),
                    BorrowKind::RawMut => {
                        self.access(id, &place.place, Depth::Deep, AccessKind::MutBorrow, span)
                    }
                    BorrowKind::Shared | BorrowKind::Mut { .. } => self.borrow(
                        id,
                        &place.place,
                        kind.is_mutable(),
                        reserved_for,
                        span,
                        destination_type.as_ref(),
                    ),
                }
            }
            Rvalue::Call {
                callee, arguments, ..
            } => {
                if let Callee::Place(operand) = callee {
                    self.read(id, operand);
                }
                for argument in arguments {
                    self.read(id, argument);
                }
                // What is called through a value or a vtable has no signature in sight, and
                // relates nothing.
                if let Callee::Function(definition) = callee {
                    self.call(id, definition, arguments, destination_type.as_ref());
                }
            }
            Rvalue::Aggregate { kind, operands, .. } => {
                for operand in operands {
                    self.read(id, operand);
                }
                match (kind, &destination_type) {
                    (AggregateKind::Tuple, Some(Type::Tuple(tuple))) => {
                        for (operand, field) in operands.iter().zip(tuple.fields()) {
                            self.flow(id, &operand.place, Some(field));
                        }
                    }
                    (AggregateKind::Array, Some(Type::Array(array))) => {
                        for operand in operands {
                            self.flow(id, &operand.place, Some(array.item()));
                        }
                    }
                    // The regions of a struct, variant or union are not known yet.
                    _ => {}
                }
            }
            Rvalue::Repeat { operand, .. } => {
                self.read(id, operand);
                if let Some(Type::Array(array)) = &destination_type {
                    self.flow(id, &operand.place, Some(array.item()));
                }
            }
            Rvalue::Literal(_)
            | Rvalue::ConstParameterValue(_)
            | Rvalue::FunctionPointer(_)
            | Rvalue::Const(_)
            | Rvalue::StaticAddress(_) => {}
        }
    }

    /// A call relates the regions of its arguments and of its result the way the signature
    /// of the callee says.
    ///
    /// The signature is the one the callee is declared with, and every call gets a copy of
    /// its own: fresh regions for its lifetimes, and the type arguments of this call for its
    /// type parameters. Each type argument gets regions of its own as well, so that `T` and
    /// `U` are only related if the signature relates them.
    fn call(
        &mut self,
        id: NodeId,
        callee: &FunctionDefinition,
        arguments: &[Operand],
        destination: Option<&Type>,
    ) {
        let Some(signature) = callee.declared_signature() else {
            return;
        };
        // The `Fn` traits are called with their arguments spread out.
        if signature.arguments().len() != arguments.len() {
            return;
        }
        let mut type_arguments = HashMap::new();
        let parameters = [Some(callee.params()), callee.impl_or_trait_params()];
        for (parameter, value) in parameters.into_iter().flatten().flat_map(Parameters::pairs) {
            if let (Parameter::Type(parameter), ParameterValue::Type(value)) = (parameter, value) {
                type_arguments.insert(parameter.clone(), self.vids.renumber(value));
            }
        }
        let mut lifetimes = HashMap::from([(Region::Static, self.static_region)]);
        let mut instantiate = Instantiate {
            vids: &mut self.vids,
            named: &mut lifetimes,
            arguments: &type_arguments,
        };
        let parameter_types: Vec<Type> = signature
            .arguments()
            .iter()
            .map(|type_| instantiate.map_type(type_))
            .collect();
        let return_type = instantiate.map_type(signature.return_type());

        for (argument, parameter_type) in arguments.iter().zip(&parameter_types) {
            self.flow(id, &argument.place, Some(parameter_type));
        }
        if let Some(destination) = destination {
            self.relate(id, &return_type, destination, Variance::Covariant);
        }
    }

    /// The value at `source` goes to a place of type `destination`.
    fn flow(&mut self, id: NodeId, source: &Place, destination: Option<&Type>) {
        if let (Some(source), Some(destination)) = (self.types.of_place(source), destination) {
            self.relate(id, &source, destination, Variance::Covariant);
        }
    }

    fn relate(&mut self, id: NodeId, from: &Type, to: &Type, variance: Variance) {
        let mut relations = Vec::new();
        relate(from, to, variance, &mut relations);
        for (longer, shorter) in relations {
            self.subset(id, longer, shorter);
        }
    }

    fn subset(&mut self, id: NodeId, longer: RegionVid, shorter: RegionVid) {
        self.facts
            .subset_base
            .push((longer.into(), shorter.into(), Point::mid(id)));
    }

    /// `place` is borrowed, and the reference goes to a place of type `destination`.
    ///
    /// `reserved_for` is the temporary a two-phase borrow goes to.
    fn borrow(
        &mut self,
        id: NodeId,
        place: &Place,
        is_mutable: bool,
        reserved_for: Option<&LocalId>,
        span: &Span,
        destination: Option<&Type>,
    ) {
        let kind = if is_mutable {
            AccessKind::MutBorrow
        } else {
            AccessKind::SharedBorrow
        };
        self.access(id, place, Depth::Deep, kind, span);

        let region = self.vids.fresh();
        if self.is_tracked(place) {
            let kind = match (is_mutable, reserved_for) {
                (false, _) => LoanKind::Shared,
                (true, None) => LoanKind::Mut,
                (true, Some(_)) => LoanKind::Reserved,
            };
            let loan = self.new_loan(id, place, kind, region, span);
            if let Some(temporary) = reserved_for {
                self.two_phase.push((loan, temporary.clone()));
            }
        }
        self.reborrow(id, place, region);

        let Some(Type::Ref(destination)) = destination else {
            return;
        };
        if let Some(destination) = region_of(&Type::Ref(destination.clone())) {
            self.subset(id, region, destination);
        }
        if let Some(target) = self.types.of_place(place) {
            let variance = if is_mutable {
                Variance::Invariant
            } else {
                Variance::Covariant
            };
            self.relate(id, &target, destination.target(), variance);
        }
    }

    fn new_loan(
        &mut self,
        id: NodeId,
        place: &Place,
        kind: LoanKind,
        origin: RegionVid,
        span: &Span,
    ) -> usize {
        let loan = self.loans.len();
        self.loans.push(Loan {
            place: place.clone(),
            kind,
            origin,
            span: span.clone(),
        });
        self.facts
            .loan_issued_at
            .push((origin.into(), LoanId(loan), Point::mid(id)));
        loan
    }

    /// Whether a borrow of `place` is a loan worth following.
    ///
    /// Not behind a shared reference: nothing can be done to what is there that the borrow
    /// would forbid, and the reference itself is kept alive by [`Self::reborrow`]. Not behind
    /// a raw pointer either, and not where the type that would say is unknown.
    fn is_tracked(&self, place: &Place) -> bool {
        place
            .projections
            .iter()
            .enumerate()
            .all(|(index, projection)| match projection {
                Projection::Field { .. } | Projection::BoxDeref => true,
                Projection::Deref => match self.types.of_prefix(place, index) {
                    Some(Type::Ref(reference)) => reference.is_mutable(),
                    _ => false,
                },
                Projection::Index(_) => false,
            })
    }

    /// A borrow of something behind a reference must not outlive that reference.
    fn reborrow(&mut self, id: NodeId, place: &Place, region: RegionVid) {
        for (index, projection) in place.projections.iter().enumerate().rev() {
            if !matches!(projection, Projection::Deref) {
                continue;
            }
            let Some(Type::Ref(reference)) = self.types.of_prefix(place, index) else {
                break;
            };
            let is_mutable = reference.is_mutable();
            if let Some(through) = region_of(&Type::Ref(reference)) {
                self.subset(id, through, region);
            }
            // A shared reference can be copied out, so whatever leads to it does not have
            // to stay.
            if !is_mutable {
                break;
            }
        }
    }

    /// A pattern matched `source`: every binding takes or borrows its part of it.
    fn bind(&mut self, id: NodeId, pattern: &Pattern, source: &Operand) {
        self.use_place(id, &source.place, &source.span);
        let mut bindings = Vec::new();
        pattern.for_each_binding_place(&source.place, &mut |binding, pattern, place| {
            bindings.push((
                binding.local_id().clone(),
                binding.by_ref_mutability(),
                pattern.type_.clone(),
                pattern.syn_repr.span().into_owned(),
                place.cloned(),
            ));
        });
        for (local, by_ref, matched_type, span, place) in bindings {
            self.define(id, &local);
            // Without a place there is nothing to say about where the value came from.
            let Some(place) = place else {
                continue;
            };
            let local_type = self.types.locals.get(&local).cloned();
            match by_ref {
                Some(is_mutable) => {
                    self.borrow(id, &place, is_mutable, None, &span, local_type.as_ref())
                }
                None => {
                    let kind = if self.is_copy(&matched_type, false) {
                        AccessKind::Copy
                    } else {
                        AccessKind::Move
                    };
                    self.access(id, &place, Depth::Deep, kind, &span);
                    self.flow(id, &place, local_type.as_ref());
                }
            }
        }
    }

    fn finish(mut self) -> BodyFacts {
        self.activate_two_phase_loans();

        let mut loans_of: HashMap<&LocalId, Vec<usize>> = HashMap::new();
        for (index, loan) in self.loans.iter().enumerate() {
            loans_of.entry(&loan.place.local).or_default().push(index);
            for node in self.overwrites.get(&loan.place.local).into_iter().flatten() {
                self.facts
                    .loan_killed_at
                    .push((LoanId(index), Point::mid(*node)));
            }
        }

        let mut invalidations = HashMap::new();
        for (index, access) in self.accesses.iter().enumerate() {
            for &loan in loans_of.get(&access.place.local).into_iter().flatten() {
                if forbids(&self.loans[loan], loan, access) {
                    self.facts
                        .loan_invalidated_at
                        .push((Point::start(access.node), LoanId(loan)));
                    invalidations.entry((access.node, loan)).or_insert(index);
                }
            }
        }

        for (node, uses) in self.uses.iter().enumerate() {
            for (variable, _) in uses {
                self.facts
                    .var_used_at
                    .push((*variable, Point::mid(NodeId::new(node))));
            }
        }
        let regions: Vec<_> = self.types.locals.values().map(regions_in).collect();
        for (variable, regions) in regions.iter().enumerate() {
            for region in regions {
                self.facts
                    .use_of_var_derefs_origin
                    .push((Variable(variable), (*region).into()));
            }
        }

        BodyFacts {
            universal: self.universal,
            facts: self.facts,
            loans: self.loans,
            accesses: self.accesses,
            invalidations,
            uses: self.uses,
            regions,
        }
    }

    /// Decide where each two-phase loan stops being a reservation.
    ///
    /// That is where the temporary holding the reference is used, if there is exactly one
    /// such node: the place is accessed as by a `&mut` there, and a second loan takes over
    /// from the reservation. A temporary that is used in several nodes or in none is not
    /// what a two-phase borrow looks like, and the loan is an ordinary `&mut` from the start.
    fn activate_two_phase_loans(&mut self) {
        let mut used_at = HashMap::<Variable, Vec<NodeId>>::new();
        for (node, uses) in self.uses.iter().enumerate() {
            for (variable, _) in uses {
                let nodes = used_at.entry(*variable).or_default();
                if nodes.last() != Some(&NodeId::new(node)) {
                    nodes.push(NodeId::new(node));
                }
            }
        }
        for (loan, temporary) in std::mem::take(&mut self.two_phase) {
            let nodes = self
                .variable(&temporary)
                .and_then(|variable| used_at.get(&variable));
            let Some(&[activation]) = nodes.map(Vec::as_slice) else {
                self.loans[loan].kind = LoanKind::Mut;
                continue;
            };
            let place = self.loans[loan].place.clone();
            let span = self.loans[loan].span.clone();
            let origin = self.loans[loan].origin;
            self.accesses.push(Access {
                place: place.clone(),
                depth: Depth::Deep,
                kind: AccessKind::MutBorrow,
                span: span.clone(),
                node: activation,
                activates: Some(loan),
            });
            self.new_loan(activation, &place, LoanKind::Mut, origin, &span);
        }
    }
}

/// The temporaries that hold a constant: `rustc` promotes such a value to a static, so a
/// reference to it stays good after the statement that made it. `r = &5;` is the example.
///
/// A temporary qualifies if it is assigned once, from a literal, a const or a function, or
/// from a tuple, array, struct or cast of such temporaries, and nothing writes to it or
/// borrows it as mutable afterwards. This is wider than what `rustc` promotes -- it does not
/// look for drop code or interior mutability -- which loses an error rather than making
/// one up.
fn promoted_temporaries(cfg: &Cfg<'_>, body: &Body) -> HashSet<LocalId> {
    let mut values: HashMap<&LocalId, Vec<&Rvalue>> = HashMap::new();
    let mut written: HashSet<&LocalId> = HashSet::new();
    for node in cfg.nodes() {
        let NodeKind::Assign { place, value, .. } = &node.kind else {
            continue;
        };
        if place.projections.is_empty() {
            values.entry(&place.local).or_default().push(value);
        } else {
            written.insert(&place.local);
        }
        if let Rvalue::Ref { place, kind, .. } = value
            && kind.is_mutable()
        {
            written.insert(&place.place.local);
        }
    }

    fn is_constant<'a>(
        body: &Body,
        local: &'a LocalId,
        values: &HashMap<&'a LocalId, Vec<&'a Rvalue>>,
        written: &HashSet<&'a LocalId>,
        depth: usize,
    ) -> bool {
        // Deep enough for any literal a person writes, and an end to a cycle.
        if depth > 64 || !body.is_generated(local) || written.contains(local) {
            return false;
        }
        let Some(&[value]) = values.get(local).map(Vec::as_slice) else {
            return false;
        };
        let all_constant = |operands: &'a [Operand]| {
            operands.iter().all(|operand| {
                operand.place.projections.is_empty()
                    && is_constant(body, &operand.place.local, values, written, depth + 1)
            })
        };
        match value {
            Rvalue::Literal(_)
            | Rvalue::Const(_)
            | Rvalue::ConstParameterValue(_)
            | Rvalue::FunctionPointer(_) => true,
            Rvalue::Aggregate { operands, .. } => all_constant(operands),
            Rvalue::Repeat { operand, .. } | Rvalue::Cast { operand, .. } => {
                all_constant(std::slice::from_ref(operand))
            }
            Rvalue::Place(_)
            | Rvalue::Ref { .. }
            | Rvalue::Call { .. }
            | Rvalue::StaticAddress(_) => false,
        }
    }

    values
        .keys()
        .filter(|local| is_constant(body, local, &values, &written, 0))
        .map(|local| (*local).clone())
        .collect()
}

/// Whether `loan`, at position `index`, forbids `access`.
fn forbids(loan: &Loan, index: usize, access: &Access) -> bool {
    if access.activates == Some(index) {
        return false;
    }
    // Reading is what a shared loan is for, and a reservation allows it until it is used.
    if !access.kind.is_write() && matches!(loan.kind, LoanKind::Shared | LoanKind::Reserved) {
        return false;
    }
    places_conflict(&loan.place, &access.place, access.depth)
}
