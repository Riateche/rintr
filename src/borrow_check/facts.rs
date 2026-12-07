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
//! access or a use that is missing loses an error. A loan that is not ended where its
//! place is overwritten, or a variable that is not marked as overwritten, makes one up.
//! Neither is put up with: where the facts for something cannot be told, the body is
//! rejected with [`unsupported`].

use {
    crate::{
        Error, ErrorId, ErrorLevel, Result, ScopePath, bail,
        borrow_check::{
            ClosureRegion,
            adt::{Adts, adt_parts},
            cfg::{Cfg, NodeId, NodeKind},
            drop::DropImpls,
            places::{Depth, Parent, PlaceTypes, TypedPlace, describe, places_conflict},
            regions::{
                AllTheSame, Instantiate, RegionVids, Relations, Variance, as_vid, region_of,
                regions_in, relate,
            },
            unsupported,
        },
        definitions::{
            Bound, Bounds, FunctionDefinition, FunctionImplementation, Knowns, Parameter,
            ParameterValue, Parameters, Requirement, StructOrVariantDefinition,
            StructVariantOrUnionDefinition, WrittenGenerics, lifetime_param_count,
        },
        error::WithErrSpan,
        execution::{
            AggregateKind, Body, BodyKind, BorrowKind, Callee, Operand, Place, Projection, Rvalue,
            WrittenType,
        },
        infer::{TryTypeMap, has_regions},
        packages::Definitions,
        scope_path::ScopePathComponent,
        type_::{
            ArrayType, DynType, FnType, Region, RegionVid, TupleType, Type,
            UnresolvedAssociatedType,
        },
        type_check::ClosureKind,
        type_check::{CastAction, LocalId, Pattern, PatternKind},
        well_known::WELL_KNOWN,
    },
    indexmap::IndexMap,
    polonius_engine::{AllFacts, Atom, FactTypes},
    proc_macro2::Span,
    std::{
        cell::RefCell,
        collections::{HashMap, HashSet},
        rc::Rc,
    },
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
    /// What each projection of `place` goes into.
    pub parents: Vec<Parent>,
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
    /// The value is dropped, or its storage goes away.
    StorageDeadOrDrop,
}

impl AccessKind {
    /// Whether a shared loan forbids the access.
    fn is_write(self) -> bool {
        match self {
            AccessKind::Copy | AccessKind::SharedBorrow => false,
            AccessKind::Move
            | AccessKind::MutBorrow
            | AccessKind::Assign
            | AccessKind::StorageDeadOrDrop => true,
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
    /// The variables each node drops, with where their scope ends.
    pub drops: Vec<Vec<(Variable, Span)>>,
    /// The regions in the type of each variable.
    pub regions: Vec<Vec<RegionVid>>,
    /// The regions that outlive the body, with the lifetimes they stand for: those of its
    /// signature, and `'static`.
    pub universal: HashMap<RegionVid, Region>,
    /// The regions that the result of the call at a node goes into as it is, with the
    /// node.
    pub results: HashSet<(NodeId, RegionVid)>,
    /// If the body is that of a closure, what each region its caller chooses is to the
    /// caller. `None` for any other body.
    pub closure: Option<HashMap<RegionVid, ClosureRegion>>,
}

impl BodyFacts {
    /// What the body of a closure needs of its caller if everything borrowed for `longer`
    /// has to be borrowed for `shorter` as well, which are two lifetimes the caller
    /// chooses.
    ///
    /// `None` if the body is not that of a closure, or if it is not for a caller to see
    /// to: what is borrowed from the closure itself for one call cannot be kept after the
    /// call, and how two lifetimes that are declared around the closure relate is known
    /// in the closure.
    pub fn requirement(
        &self,
        longer: Origin,
        shorter: Origin,
    ) -> Option<(ClosureRegion, ClosureRegion)> {
        let closure = self.closure.as_ref()?;
        let region = |origin: Origin| {
            let vid = RegionVid(usize::from(origin) as u32);
            match closure.get(&vid) {
                Some(region) => Some(region.clone()),
                None => self.universal.get(&vid).cloned().map(ClosureRegion::Named),
            }
        };
        match (region(longer)?, region(shorter)?) {
            (ClosureRegion::Receiver, _) => None,
            (ClosureRegion::Named(_), ClosureRegion::Named(_)) => None,
            requirement => Some(requirement),
        }
    }
}

pub fn collect(cfg: &Cfg<'_>, body: &Body, definitions: Definitions<'_>) -> Result<BodyFacts> {
    let scope_path = body.scope_path();
    let knowns = body.knowns();
    let vids = RegionVids::default();
    let adts = Adts::new(definitions);
    let locals: IndexMap<LocalId, Type> = body
        .locals()
        .iter()
        .map(|(local, declaration)| Ok((local.clone(), vids.renumber(&adts, &declaration.type_)?)))
        .collect::<Result<_>>()
        .or_err_span(body.primary_span())?;
    // The lifetimes that are written down are not the body's to choose: whatever is
    // borrowed for one of them stays borrowed after the body returns. `'static` is one of
    // them in any body.
    let static_region = vids.fresh();
    let mut types = PlaceTypes {
        locals,
        adts,
        vids,
        static_region,
        drop_impls: DropImpls::default(),
        scope_path,
        knowns,
        universal: RefCell::new(HashMap::from([(Region::Static, static_region)])),
        required_static: RefCell::new(Vec::new()),
    };
    // A body with generic parameters can have a local of an associated type that the
    // bounds decide.
    for index in 0..types.locals.len() {
        let type_ = types
            .normalize(&types.locals[index])
            .or_err_span(body.primary_span())?;
        types.locals[index] = type_;
    }
    let is_closure = matches!(body.kind(), BodyKind::Closure);
    // What each region the caller of a closure chooses is to the caller.
    let mut closure = HashMap::<RegionVid, ClosureRegion>::new();
    // What a type written for an argument or the result of a closure says of its regions.
    let mut written = Vec::<(RegionVid, RegionVid)>::new();
    // What the body may take as given about those lifetimes, as `(longer, shorter)`.
    let mut known = Vec::<(RegionVid, RegionVid)>::new();
    // The types whose being well formed the body may rely on.
    let mut given_types = Vec::<Type>::new();
    // The scopes whose declared bounds the body may rely on.
    let mut scopes = Vec::<ScopePath>::new();
    match body.kind() {
        BodyKind::Function(signature) => {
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
                let type_ = types
                    .given(declared)
                    .and_then(|type_| types.normalize(&type_))
                    .or_err_span(body.primary_span())?;
                // The local is what the signature says it is, lifetimes aside. If not,
                // something resolved the type further, and the local keeps regions of its
                // own.
                if types.locals.get(local) != Some(&type_) {
                    let error = unsupported(format_args!(
                        "an argument or a result that is declared as `{declared}` and is of \
                         another type in the body"
                    ));
                    return Err(error.or_span(body.primary_span()));
                }
                given_types.push(type_.clone());
                types.locals.insert(local.clone(), type_);
            }
            // The bounds written on the function, and on the `impl` or the trait it is in.
            scopes.push(scope_path.clone());
            if let Some(parent) = scope_path.parent()
                && matches!(
                    parent.last(),
                    Some(ScopePathComponent::Impl(_) | ScopePathComponent::Trait(_))
                )
            {
                // The type an `impl` is for is well formed in all of it.
                let self_type = definitions
                    .item_graph
                    .scope(&parent)
                    .or_err_span(body.primary_span())?
                    .self_type
                    .clone();
                if let Some(self_type) = self_type {
                    let self_type = types.given(&self_type).or_err_span(body.primary_span())?;
                    given_types.push(self_type);
                }
                scopes.push(parent);
            }
        }
        BodyKind::Const => {
            let return_place = body.return_place();
            if let Some(type_) = body.local_type(return_place) {
                let type_ = AllTheSame {
                    adts: &types.adts,
                    region: static_region,
                }
                .try_map_type(type_)
                .or_err_span(body.primary_span())?;
                types.locals.insert(return_place.clone(), type_);
            }
        }
        // Whoever calls a closure chooses every lifetime in what it captures, what it
        // takes and what it returns, and the body knows nothing of how they relate.
        BodyKind::Closure => {
            let mut note = |vid: RegionVid, region: ClosureRegion| {
                let name = Region::Anon(closure.len() as u32);
                types.universal.borrow_mut().insert(name, vid);
                closure.insert(vid, region);
            };
            let mut arguments = body.arguments().iter();
            if let Some(type_) = arguments.next().and_then(|local| types.locals.get(local)) {
                let captured = match type_ {
                    Type::Ref(receiver) => {
                        if let Some(vid) = as_vid(receiver.region()) {
                            note(vid, ClosureRegion::Receiver);
                        }
                        receiver.target()
                    }
                    type_ => type_,
                };
                for (index, vid) in regions_in(captured).into_iter().enumerate() {
                    note(vid, ClosureRegion::Captured(index));
                }
                given_types.push(type_.clone());
            }
            let mut count = 0;
            for type_ in arguments.filter_map(|local| types.locals.get(local)) {
                for vid in regions_in(type_) {
                    note(vid, ClosureRegion::Argument(count));
                    count += 1;
                }
                given_types.push(type_.clone());
            }
            if let Some(type_) = types.locals.get(body.return_place()) {
                for (index, vid) in regions_in(type_).into_iter().enumerate() {
                    note(vid, ClosureRegion::Returned(index));
                }
                given_types.push(type_.clone());
            }
            // A closure can name the lifetimes of everything it is written in.
            let mut scope = scope_path.parent();
            while let Some(around) = scope {
                scope = around.parent();
                scopes.push(around);
            }
        }
    }
    for scope in &scopes {
        let declared = definitions
            .scope_bounds(scope, knowns, ErrorLevel::Detailed)
            .or_err_span(body.primary_span())?;
        for bound in declared.items() {
            match bound {
                Bound::Region {
                    longer, shorter, ..
                } => {
                    let longer = types.universal_vid(longer);
                    let shorter = types.universal_vid(shorter);
                    known.extend(longer.zip(shorter));
                }
                Bound::Type {
                    type_: bounded,
                    requirements,
                    ..
                } => {
                    for shorter in requirements.iter().filter_map(Requirement::as_outlives) {
                        let Some(shorter) = types.universal_vid(shorter) else {
                            continue;
                        };
                        let bounded = types.given(bounded).or_err_span(body.primary_span())?;
                        let longer = regions_in(&bounded);
                        known.extend(longer.into_iter().map(|longer| (longer, shorter)));
                    }
                }
                Bound::AssociatedType { .. } => {}
            }
        }
    }
    // A local whose type is written with lifetimes has those lifetimes, wherever it is
    // used.
    for (local, declaration) in body.locals() {
        let Some(ascription) = &declaration.written_type else {
            continue;
        };
        if declaration.type_ != ascription.type_ {
            let error = unsupported(format_args!(
                "the written type `{}` of a variable that is of another type",
                ascription.type_
            ));
            return Err(error.or_span(&ascription.span));
        }
        let type_ = types
            .written(&ascription.type_)
            .or_err_span(&ascription.span)?;
        // The regions of what a closure takes and returns are the caller's, and stay.
        // The lifetimes that are written are the same as those.
        let is_given = body.arguments().contains(local) || body.return_place() == local;
        if is_closure && is_given {
            let mut relations = Relations::default();
            let given = &types.locals[local];
            relate(
                &types.adts,
                &type_,
                given,
                Variance::Invariant,
                &mut relations,
            )
            .or_err_span(&ascription.span)?;
            written.extend(relations.pairs);
            continue;
        }
        types.locals.insert(local.clone(), type_);
    }
    for type_ in &given_types {
        types
            .implied_outlives(type_, &mut known)
            .or_err_span(body.primary_span())?;
    }
    // Drop code can use what the value borrows, so a value that will be dropped keeps those
    // borrows alive until then.
    let mut drop_regions = IndexMap::new();
    for (local, type_) in &types.locals {
        let regions = types
            .drop_regions(type_, knowns)
            .or_err_span(body.primary_span())?;
        if !regions.is_empty() {
            drop_regions.insert(local.clone(), regions);
        }
    }
    let mut collector = Collector {
        body,
        knowns,
        types,
        facts: AllFacts::default(),
        known,
        results: HashSet::new(),
        closure: is_closure.then_some(closure),
        bounds: HashMap::new(),
        pointer_edges: Vec::new(),
        fixed: Vec::new(),
        pointer_calls: Vec::new(),
        loans: Vec::new(),
        accesses: Vec::new(),
        uses: vec![Vec::new(); cfg.nodes().len()],
        drops: vec![Vec::new(); cfg.nodes().len()],
        drop_regions,
        overwrites: HashMap::new(),
        two_phase: Vec::new(),
    };

    for (longer, shorter) in written {
        collector.subset(NodeId::new(0), longer, shorter);
    }
    let everywhere_static = collector.types.take_required_static();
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
        collector
            .node(id, &node.kind)
            .or_err_span(node.kind.span().unwrap_or(body.primary_span()))?;
        // An `impl` that is written for `'static` and was used here applies only to
        // what is borrowed for that long. One that the types of the locals use is used
        // wherever the local is.
        for region in collector.types.take_required_static() {
            collector.subset(id, region, static_region);
        }
        for region in &everywhere_static {
            collector.subset(id, *region, static_region);
        }
    }
    collector.finish(cfg)
}

/// A `&` or `&mut` of a place.
struct Borrow<'a> {
    place: TypedPlace,
    /// The type of the value that is borrowed. It is not the type of `place` where the
    /// place stands for more than is borrowed, as the whole slice does for one element.
    target: Type,
    is_mutable: bool,
    /// The temporary the reference goes to, if the borrow is a two-phase one.
    reserved_for: Option<&'a LocalId>,
    span: &'a Span,
}

/// A variable a pattern binds.
struct Binding {
    local: LocalId,
    /// Whether it is a `ref` or a `ref mut` binding, and which.
    by_ref_mutability: Option<bool>,
    /// The type of the value the binding matches, as type checking has it.
    matched_type: Type,
    span: Span,
    matched: Matched,
}

/// What a pattern is matched against.
#[derive(Clone)]
struct Matched {
    /// Where the value is. If `is_exact` is false, the value is a part of what is there
    /// that the place cannot name: an element of a slice counted from its end, or a range
    /// of elements. Whatever is done to the part is then taken as done to the whole.
    place: TypedPlace,
    /// The type of the value, with the regions it has there.
    type_: Type,
    is_exact: bool,
}

impl Matched {
    /// The part of the value that `projection` leads to, which is of type `type_`.
    fn project(&self, projection: Projection, type_: Type) -> Self {
        let place = if self.is_exact {
            self.place.clone().project(projection, type_.clone())
        } else {
            self.place.clone()
        };
        Self {
            place,
            type_,
            is_exact: self.is_exact,
        }
    }

    /// A part of the value, of type `type_`, that no place names.
    fn part(&self, type_: Type) -> Self {
        Self {
            place: self.place.clone(),
            type_,
            is_exact: false,
        }
    }

    /// What a pattern has to look at to decide if it matches: `depth` is how far into the
    /// value it looks.
    fn test(&self, depth: Depth) -> Test {
        Test {
            place: self.place.clone(),
            depth: if self.is_exact { depth } else { Depth::Deep },
        }
    }
}

/// A read of a place that a pattern makes to decide if it matches.
struct Test {
    place: TypedPlace,
    depth: Depth,
}

/// What matching a pattern does.
#[derive(Default)]
struct PatternParts {
    tests: Vec<Test>,
    bindings: Vec<Binding>,
}

/// The signature of a function in a single call: see [`Collector::signature`].
struct Signature {
    parameters: Vec<Type>,
    return_type: Type,
    /// The type the `impl` the function is in is for.
    self_type: Option<Type>,
    /// The bounds the function declares on its lifetimes, as `(longer, shorter)`.
    declared: Vec<(RegionVid, RegionVid)>,
    /// The closures among the type arguments, with what the function says it calls each
    /// with.
    closures: Vec<ClosureBound>,
    /// The regions that are the same, as `(longer, shorter)` both ways round: because the
    /// function is named through a type that is written with lifetimes, or because a
    /// trait object among the type arguments says what the arguments of its trait are.
    linked: Vec<(RegionVid, RegionVid)>,
}

/// A bound like `F: FnMut(&'a u32) -> R` for one use of a function, where `F` is a closure.
struct ClosureBound {
    /// The type of the closure, with the regions this use of the function gave it.
    closure: Type,
    /// The tuple of what the closure is called with.
    arguments: Type,
    /// What it returns, if the bound says.
    output: Option<Type>,
    /// The regions of the lifetimes that are left out in `arguments`.
    elided_arguments: Vec<RegionVid>,
    /// The same of `output`.
    elided_output: Vec<RegionVid>,
}

/// The regions that the lifetimes the body of a closure cannot choose are, where the
/// closure is called or given away: see [`ClosureRegion`].
struct ClosureRegions {
    captured: Vec<RegionVid>,
    receiver: Option<RegionVid>,
    arguments: Vec<RegionVid>,
    returned: Vec<RegionVid>,
}

fn is_closure_type(type_: &Type) -> bool {
    match type_ {
        Type::Struct(struct_) => struct_.is_closure(),
        _ => false,
    }
}

/// Gives a call of a function pointer a region of its own for every lifetime in the
/// arguments of the pointer. A function pointer among the arguments is left as it is: its
/// lifetimes are for whoever calls that one to choose.
struct Choose<'a, 'b> {
    vids: &'a RegionVids,
    adts: &'a Adts<'b>,
    /// The regions made so far, each with the one it was made for.
    chosen: Vec<(RegionVid, RegionVid)>,
}

impl TryTypeMap for Choose<'_, '_> {
    type Error = Error;

    fn try_map_type(&mut self, type_: &Type) -> Result<Type> {
        match type_ {
            Type::Fn(_) => Ok(type_.clone()),
            _ => {
                let adts = self.adts;
                adts.map_parts(self, type_)
            }
        }
    }

    fn try_map_region(&mut self, region: &Region) -> Result<Region> {
        let chosen = self.vids.fresh();
        if let Some(original) = as_vid(region) {
            self.chosen.push((chosen, original));
        }
        Ok(Region::Var(chosen))
    }
}

struct Collector<'a> {
    body: &'a Body,
    knowns: &'a Knowns,
    types: PlaceTypes<'a>,
    /// What the body may take as given about its regions, as `(longer, shorter)`.
    known: Vec<(RegionVid, RegionVid)>,
    /// See [`BodyFacts::results`].
    results: HashSet<(NodeId, RegionVid)>,
    /// See [`BodyFacts::closure`].
    closure: Option<HashMap<RegionVid, ClosureRegion>>,
    /// The bounds declared by the scopes asked about so far.
    bounds: HashMap<ScopePath, Rc<Bounds>>,
    /// The relations between lifetimes that function pointers take, with the node that
    /// asks for each: see [`Relations::pointer_pairs`].
    pointer_edges: Vec<(RegionVid, RegionVid, NodeId)>,
    /// The lifetimes in the arguments of a function that is used as a value which are not
    /// free for every caller to choose: see [`Self::function_pointer`].
    fixed: Vec<RegionVid>,
    /// The calls of function pointers: the node, a region the call chose for a lifetime
    /// in the arguments of the pointer, and the region the type of the pointer has there.
    pointer_calls: Vec<(NodeId, RegionVid, RegionVid)>,
    facts: AllFacts<Atoms>,
    loans: Vec<Loan>,
    accesses: Vec<Access>,
    uses: Vec<Vec<(Variable, Span)>>,
    drops: Vec<Vec<(Variable, Span)>>,
    /// The locals whose drop may use what the value borrows, with the regions that have to
    /// be alive for it.
    ///
    /// For these, and only these, Polonius is told where they get a value and where it is
    /// gone, so that it knows where there is still something to drop. A value that is moved
    /// out in parts counts as still there, which keeps its borrows for longer than needed.
    drop_regions: IndexMap<LocalId, Vec<RegionVid>>,
    /// The nodes after which a local no longer holds what it held: it is assigned as a whole,
    /// or its storage is gone. A loan of the local or of something reached through it ends
    /// there.
    overwrites: HashMap<LocalId, Vec<NodeId>>,
    /// The loans made as two-phase, with the temporary the reference went to.
    two_phase: Vec<(usize, LocalId)>,
}

impl Collector<'_> {
    fn node(&mut self, id: NodeId, kind: &NodeKind<'_>) -> Result<()> {
        match kind {
            // The arguments go away with the call. Nothing else is left to go: every other
            // local was dealt with on the way here.
            NodeKind::Return { span } => {
                for argument in self.body.arguments() {
                    self.access(
                        id,
                        &Place::local(argument.clone()),
                        Depth::Shallow,
                        AccessKind::StorageDeadOrDrop,
                        span,
                    )?;
                }
            }
            NodeKind::Entry => {
                for argument in self.body.arguments() {
                    self.initialize(id, argument)?;
                }
            }
            NodeKind::LoopHead => {}
            NodeKind::Drop { local, scope_end } => {
                self.access(
                    id,
                    &Place::local(local.clone()),
                    Depth::Drop,
                    AccessKind::StorageDeadOrDrop,
                    scope_end,
                )?;
                if self.dropped(id, local, scope_end)? {
                    // Nothing is left to drop a second time.
                    let path = Path(self.variable(local)?.0);
                    self.facts.path_moved_at_base.push((path, Point::mid(id)));
                }
            }
            NodeKind::Assign { place, value, span } => {
                self.rvalue(id, place, value)?;
                self.write(id, place, span)?;
            }
            NodeKind::Ascribe { place, type_ } => self.ascribe(id, place, type_)?,
            NodeKind::Branch(operand) | NodeKind::Guard(operand) => self.read(id, operand)?,
            NodeKind::Inspect(operand) => self.use_place(id, &operand.place, &operand.span)?,
            NodeKind::Bind { pattern, source } => self.bind(id, pattern, source)?,
            NodeKind::StorageDead { local, scope_end } => {
                self.access(
                    id,
                    &Place::local(local.clone()),
                    Depth::Shallow,
                    AccessKind::StorageDeadOrDrop,
                    scope_end,
                )?;
                self.overwrites.entry(local.clone()).or_default().push(id);
            }
        }
        Ok(())
    }

    fn variable(&self, local: &LocalId) -> Result<Variable> {
        match self.body.locals().get_index_of(local) {
            Some(index) => Ok(Variable(index)),
            None => bail!(
                ErrorLevel::Detailed,
                "borrow check met a local that the body does not declare"
            ),
        }
    }

    /// The value in `place` is of the type `written`: whatever it borrows is borrowed for
    /// the lifetimes that are written.
    fn ascribe(&mut self, id: NodeId, place: &Place, written: &WrittenType) -> Result<()> {
        // What flowed into the place is still to be held to this, so the place is in use.
        self.use_place(id, place, &written.span)?;
        let written = self.types.written(&written.type_)?;
        let written = self.types.normalize(&written)?;
        self.flow(id, place, &written)
    }

    fn use_place(&mut self, id: NodeId, place: &Place, span: &Span) -> Result<()> {
        let variable = self.variable(&place.local)?;
        self.uses[id.index()].push((variable, span.clone()));
        Ok(())
    }

    /// The local gets a new value as a whole.
    fn define(&mut self, id: NodeId, local: &LocalId) -> Result<()> {
        let variable = self.variable(local)?;
        self.facts.var_defined_at.push((variable, Point::mid(id)));
        self.overwrites.entry(local.clone()).or_default().push(id);
        self.initialize(id, local)
    }

    /// The value of the local is dropped, if it has one. Returns whether that is something
    /// Polonius is told about.
    fn dropped(&mut self, id: NodeId, local: &LocalId, span: &Span) -> Result<bool> {
        if !self.drop_regions.contains_key(local) {
            return Ok(false);
        }
        let variable = self.variable(local)?;
        self.facts.var_dropped_at.push((variable, Point::mid(id)));
        self.drops[id.index()].push((variable, span.clone()));
        Ok(true)
    }

    /// The local has a value to drop from here on.
    fn initialize(&mut self, id: NodeId, local: &LocalId) -> Result<()> {
        if self.drop_regions.contains_key(local) {
            let path = Path(self.variable(local)?.0);
            self.facts
                .path_assigned_at_base
                .push((path, Point::mid(id)));
        }
        Ok(())
    }

    fn access(
        &mut self,
        id: NodeId,
        place: &Place,
        depth: Depth,
        kind: AccessKind,
        span: &Span,
    ) -> Result<()> {
        // Only a dereference can lead behind a raw pointer, and only then are the types
        // along the place worth working out.
        let has_deref = place
            .projections
            .iter()
            .any(|projection| matches!(projection, Projection::Deref));
        if has_deref && is_behind_raw_pointer(&self.types.typed(place)?) {
            return Ok(());
        }
        self.add_access(id, place, depth, kind, span)
    }

    /// [`Self::access`] for a place whose types are known already.
    fn access_typed(
        &mut self,
        id: NodeId,
        place: &TypedPlace,
        depth: Depth,
        kind: AccessKind,
        span: &Span,
    ) -> Result<()> {
        if is_behind_raw_pointer(place) {
            return Ok(());
        }
        self.add_access(id, &place.place, depth, kind, span)
    }

    fn add_access(
        &mut self,
        id: NodeId,
        place: &Place,
        depth: Depth,
        kind: AccessKind,
        span: &Span,
    ) -> Result<()> {
        // Only a move of the whole value leaves nothing to drop.
        if kind == AccessKind::Move
            && place.projections.is_empty()
            && self.drop_regions.contains_key(&place.local)
        {
            let path = Path(self.variable(&place.local)?.0);
            self.facts.path_moved_at_base.push((path, Point::mid(id)));
        }
        self.accesses.push(Access {
            place: place.clone(),
            depth,
            kind,
            span: span.clone(),
            node: id,
            activates: None,
        });
        Ok(())
    }

    /// Whether a value of `type_` is copied when it is read. `known` is what lowering
    /// decided, which is right unless the answer takes the bounds of the body.
    fn is_copy(&self, type_: &Type, known: bool) -> bool {
        known
            || (!self.knowns.is_empty()
                && self.types.adts.definitions().is_copy(type_, self.knowns))
    }

    /// Whether a binding that takes a value of `type_` copies it. Unlike for an operand,
    /// lowering left no answer.
    fn binding_is_copy(&self, type_: &Type) -> bool {
        self.types.adts.definitions().is_copy(type_, self.knowns)
    }

    /// An operand is read: copied, or moved out of its place.
    fn read(&mut self, id: NodeId, operand: &Operand) -> Result<()> {
        self.use_place(id, &operand.place, &operand.span)?;
        let kind = if self.is_copy(&operand.type_, operand.is_copy) {
            AccessKind::Copy
        } else {
            AccessKind::Move
        };
        self.access(id, &operand.place, Depth::Deep, kind, &operand.span)
    }

    /// A place is assigned: what it held is dropped, and the new value is written.
    fn write(&mut self, id: NodeId, place: &Place, span: &Span) -> Result<()> {
        if place.projections.is_empty() {
            self.dropped(id, &place.local, span)?;
            self.define(id, &place.local)?;
        } else {
            // Writing a part of a local needs the rest of it, and whatever leads there.
            self.use_place(id, place, span)?;
        }
        self.access(id, place, Depth::Drop, AccessKind::Assign, span)
    }

    /// What computing `value` reads and borrows, and how regions flow from it into
    /// `destination`.
    fn rvalue(&mut self, id: NodeId, destination: &Place, value: &Rvalue) -> Result<()> {
        let destination_type = self.types.of_place(destination)?;
        match value {
            Rvalue::Place(operand) => {
                self.read(id, operand)?;
                self.flow(id, &operand.place, &destination_type)?;
            }
            Rvalue::Cast {
                operand,
                action,
                destination_type: written,
                ..
            } => {
                self.read(id, operand)?;
                let source = self.types.of_place(&operand.place)?;
                if has_regions(written) {
                    // The value is made into the type that is written, and goes on from
                    // there to wherever it is kept.
                    let written = self.types.written(written)?;
                    let written = self.types.normalize(&written)?;
                    self.cast(id, &source, &written, action)?;
                    self.relate(id, &written, &destination_type, Variance::Covariant)?;
                } else {
                    self.cast(id, &source, &destination_type, action)?;
                }
            }
            Rvalue::Ref { place, kind, span } => {
                self.use_place(id, &place.place, span)?;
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
                    )?,
                    BorrowKind::RawMut => {
                        self.access(id, &place.place, Depth::Deep, AccessKind::MutBorrow, span)?
                    }
                    BorrowKind::Shared | BorrowKind::Mut { .. } => {
                        let place = self.types.typed(&place.place)?;
                        let target = place.type_().clone();
                        self.borrow(
                            id,
                            Borrow {
                                place,
                                target,
                                is_mutable: kind.is_mutable(),
                                reserved_for,
                                span,
                            },
                            &destination_type,
                        )?
                    }
                }
            }
            Rvalue::Call {
                callee, arguments, ..
            } => {
                if let Callee::Place(operand) = callee {
                    self.read(id, operand)?;
                }
                for argument in arguments {
                    self.read(id, argument)?;
                }
                let destination = &destination_type;
                match callee {
                    // What a method of a trait object asks is what the trait declares.
                    Callee::Function(definition, written) => {
                        self.call(id, definition, written, arguments, destination)?
                    }
                    Callee::VtableSlot { method, .. } => {
                        let written = WrittenGenerics::default();
                        self.call(id, method, &written, arguments, destination)?
                    }
                    Callee::Place(pointer) => {
                        self.call_pointer(id, pointer, arguments, destination)?
                    }
                }
            }
            Rvalue::Aggregate { kind, operands, .. } => {
                for operand in operands {
                    self.read(id, operand)?;
                }
                match (kind, &destination_type) {
                    (AggregateKind::Tuple, Type::Tuple(tuple)) => {
                        for (operand, field) in operands.iter().zip(tuple.fields()) {
                            self.flow(id, &operand.place, field)?;
                        }
                    }
                    (AggregateKind::Array, Type::Array(array)) => {
                        for operand in operands {
                            self.flow(id, &operand.place, array.item())?;
                        }
                    }
                    (AggregateKind::StructOrVariant(definition), type_) => {
                        let variant = match definition {
                            StructOrVariantDefinition::Struct(_) => 0,
                            StructOrVariantDefinition::Variant(variant) => variant.index(),
                        };
                        self.construct(id, type_, variant, 0, operands)?;
                    }
                    (AggregateKind::Union { field_index, .. }, type_) => {
                        self.construct(id, type_, 0, *field_index, operands)?;
                    }
                    (_, type_) => bail!(unsupported(format_args!(
                        "a tuple or an array that goes to a place of type `{type_}`"
                    ))),
                }
            }
            Rvalue::Repeat { operand, .. } => {
                self.read(id, operand)?;
                match &destination_type {
                    Type::Array(array) => self.flow(id, &operand.place, array.item())?,
                    type_ => bail!(unsupported(format_args!(
                        "an array that goes to a place of type `{type_}`"
                    ))),
                }
            }
            // The value is a pointer to the static, which holds what it is declared to
            // hold, and that borrows nothing that ever goes away. What is written through
            // the pointer has to be that as well, so the two types are the same both ways.
            Rvalue::StaticAddress(definition) => {
                let Type::Pointer(pointer) = &destination_type else {
                    bail!(
                        ErrorLevel::Detailed,
                        "borrow check met the address of a static that does not go to a pointer"
                    );
                };
                let declared = AllTheSame {
                    adts: &self.types.adts,
                    region: self.types.static_region,
                }
                .try_map_type(definition.type_())?;
                self.relate(id, &declared, pointer.target(), Variance::Invariant)?;
            }
            // The same goes for the memory a const made up for a promoted value is kept in:
            // it is never freed, and what is in it was checked to borrow nothing that is.
            Rvalue::ConstAddress(definition) => {
                let Type::Pointer(pointer) = &destination_type else {
                    bail!(
                        ErrorLevel::Detailed,
                        "borrow check met the address of a const that does not go to a pointer"
                    );
                };
                let declared = AllTheSame {
                    adts: &self.types.adts,
                    region: self.types.static_region,
                }
                .try_map_type(definition.type_())?;
                self.relate(id, &declared, pointer.target(), Variance::Invariant)?;
            }
            Rvalue::FunctionPointer(definition) => {
                self.function_pointer(id, definition, &destination_type)?
            }
            Rvalue::Literal(_) | Rvalue::ConstParameterValue(_) | Rvalue::Const(_) => {}
        }
        Ok(())
    }

    /// A value of type `from` is turned into one of type `to` by an `as`, or by a coercion
    /// that works as one.
    fn cast(&mut self, id: NodeId, from: &Type, to: &Type, action: &CastAction) -> Result<()> {
        match action {
            // A number borrows nothing, and the other one is never reached.
            CastAction::Number { .. } | CastAction::Uninhabited => Ok(()),
            CastAction::Bits | CastAction::Thin | CastAction::Unsize(_) => {
                match (from, to) {
                    // The pointer has no lifetime, and is not followed after this. What
                    // it points at is still what the reference pointed at.
                    (Type::Ref(from), Type::Pointer(to)) => {
                        let variance = if to.is_mutable() {
                            Variance::Invariant
                        } else {
                            Variance::Covariant
                        };
                        self.relate(id, from.target(), to.target(), variance)
                    }
                    // Nothing is checked of a cast from a raw pointer or to one, as in
                    // the compiler: it may be to a pointer to any other type.
                    (Type::Pointer(_), _) | (_, Type::Pointer(_)) => Ok(()),
                    _ => self.relate(id, from, to, Variance::Covariant),
                }
            }
            CastAction::UnsizeToDyn { .. } => self.unsize(id, from, to),
        }
    }

    /// A value of type `from` is used as one of type `to`, which has a trait object where
    /// the first has the type that is made into it, behind a reference.
    fn unsize(&mut self, id: NodeId, from: &Type, to: &Type) -> Result<()> {
        match (from, to) {
            (Type::Dyn(_), Type::Dyn(_)) => self.relate(id, from, to, Variance::Covariant),
            (_, Type::Dyn(target)) => self.make_object(id, from, target),
            (Type::Ref(from_), Type::Ref(to_)) => {
                match (region_of(from), region_of(to)) {
                    (Some(longer), Some(shorter)) => self.subset(id, longer, shorter),
                    _ => bail!(unsupported("a reference that the checker gave no region")),
                }
                self.unsize(id, from_.target(), to_.target())
            }
            // Nothing is checked of a raw pointer.
            (Type::Pointer(_), _) | (_, Type::Pointer(_)) => Ok(()),
            _ => self.relate(id, from, to, Variance::Covariant),
        }
    }

    /// A value of type `source` is made into the trait object `target`.
    ///
    /// Whatever the value borrows has to live for as long as the trait object says what
    /// is in it does. And what the trait object says of the trait -- its arguments, and
    /// its associated types -- is what the type of the value implements.
    fn make_object(&mut self, id: NodeId, source: &Type, target: &DynType) -> Result<()> {
        let Some(shorter) = as_vid(target.region()) else {
            bail!(unsupported(
                "a trait object that the checker gave no region"
            ));
        };
        for longer in regions_in(source) {
            self.subset(id, longer, shorter);
        }
        let mut said = target.binding_values().to_vec();
        for value in target.trait_().params() {
            if let ParameterValue::Type(value) = value {
                said.push(value.clone());
            }
        }
        if said.iter().all(|type_| regions_in(type_).is_empty()) {
            return Ok(());
        }
        let path = target.trait_().trait_().trait_path();
        let implemented = if source.is_parameter() {
            None
        } else {
            self.types.implemented(source, target.trait_())?
        };
        let Some(implemented) = implemented else {
            bail!(unsupported(format_args!(
                "a value of type `{source}` made into the trait object `{target}`"
            )));
        };
        let invariant = Variance::Invariant;
        let values = implemented.params().iter().zip(target.trait_().params());
        for (from, to) in values {
            if let (ParameterValue::Type(from), ParameterValue::Type(to)) = (from, to) {
                self.relate(id, from, to, invariant)?;
            }
        }
        for (key, value) in target.bindings() {
            if regions_in(value).is_empty() {
                continue;
            }
            if key.trait_path() != path {
                bail!(unsupported(format_args!(
                    "a value of type `{source}` made into the trait object `{target}`, \
                     which says what an associated type of another trait is"
                )));
            }
            let projection = UnresolvedAssociatedType::new(
                source.clone(),
                implemented.clone(),
                key.ident().clone(),
            );
            let found = self.types.normalize(&Type::from(projection))?;
            self.relate(id, &found, value, invariant)?;
        }
        Ok(())
    }

    /// The signature `callee` is declared with, prepared for a single call: fresh regions for
    /// its lifetimes, and the type arguments of this use for its type parameters. Each type
    /// argument gets regions of its own as well, so that `T` and `U` are only related if
    /// the signature relates them.
    ///
    /// The exception is what `written` has, the lifetimes the source names where it names
    /// the function. One in a type argument of the function is that lifetime, as is a
    /// lifetime argument, as in `f::<&'a str>()` and `f::<'a>()`. And the type the function
    /// is named through is the `Self` it is used with, as in `Vec::<&'a str>::new()`.
    ///
    /// `None` for a function that is declared with no signature.
    fn signature(
        &mut self,
        callee: &FunctionDefinition,
        written: &WrittenGenerics,
    ) -> Result<Option<Signature>> {
        let Some(declaration) = callee.declaration() else {
            return Ok(None);
        };
        let signature = declaration.fn_type();
        let mut type_arguments = HashMap::new();
        let parameters = [Some(callee.params()), callee.impl_or_trait_params()];
        for (parameter, value) in parameters.into_iter().flatten().flat_map(Parameters::pairs) {
            if let (Parameter::Type(parameter), ParameterValue::Type(value)) = (parameter, value) {
                let value = self.types.written(value)?;
                type_arguments.insert(parameter.clone(), value);
            }
        }
        // The arguments that are written for the function itself, with their lifetimes.
        let written_arguments = written.arguments.iter().flatten();
        let written_arguments: Vec<(&Parameter, &ParameterValue)> = callee
            .params()
            .params()
            .iter()
            .zip(written_arguments)
            .collect();
        for (parameter, value) in &written_arguments {
            if let (Parameter::Type(parameter), ParameterValue::Type(value)) = (parameter, value)
                && has_regions(value)
            {
                let value = self.types.written(value)?;
                type_arguments.insert(parameter.clone(), value);
            }
        }
        // The bounds written on the function, and on the `impl` or the trait it is in.
        let definitions = self.types.adts.definitions();
        let scope = callee.fn_scope_path();
        let mut scopes = vec![scope.clone()];
        let mut self_type = None;
        if let Some(parent) = scope.parent()
            && matches!(
                parent.last(),
                Some(ScopePathComponent::Impl(_) | ScopePathComponent::Trait(_))
            )
        {
            self_type = definitions.item_graph.scope(&parent)?.self_type.clone();
            scopes.push(parent);
        }
        // A closure among the type arguments is held to what the bounds say it is called
        // with: see [`Self::hold_closure`]. And a trait object among them is used the way
        // the bounds say.

        // Where a method is used as the trait declares it and not as an `impl` does, the
        // lifetime parameters of the trait are what the trait is used with for `Self`.
        let is_of_trait = scopes
            .last()
            .is_some_and(|scope| matches!(scope.last(), Some(ScopePathComponent::Trait(_))));
        let trait_ = callee.trait_instance().filter(|trait_| {
            is_of_trait && lifetime_param_count(trait_.trait_().explicit_params()) != 0
        });
        let mut trait_lifetimes = Vec::new();
        if let Some(trait_) = trait_ {
            let trait_self = callee
                .impl_or_trait_params()
                .and_then(|parameters| parameters.params().first())
                .and_then(Parameter::as_type)
                .and_then(|parameter| type_arguments.get(parameter));
            let used = match trait_self {
                Some(trait_self) => self.types.used_trait(trait_self, trait_)?,
                None => None,
            };
            let Some(used) = used else {
                bail!(unsupported(
                    "a method of a trait that has lifetime parameters, \
                    used where nothing says what they are"
                ));
            };
            let parameters = trait_.trait_().explicit_params().iter();
            for pair in parameters.zip(used.params()) {
                if let (Parameter::Lifetime(parameter), ParameterValue::Region(region)) = pair
                    && let Some(vid) = as_vid(region.region())
                {
                    trait_lifetimes.push((Region::Param(parameter.clone()), vid));
                }
            }
        }
        // A trait object that a method of its trait is called on says what the arguments
        // of the trait are.
        let mut object = None;
        if let Some(Type::Dyn(_)) = callee.self_type() {
            let values = callee.impl_or_trait_params().into_iter();
            let mut values = values
                .flat_map(Parameters::pairs)
                .filter_map(|pair| match pair {
                    (Parameter::Type(parameter), _) => type_arguments.get(parameter),
                    (Parameter::Lifetime(_) | Parameter::Const(_), _) => None,
                });
            if let Some(Type::Dyn(called)) = values.next() {
                let values: Vec<Type> = values.cloned().collect();
                object = Some((called.clone(), values));
            }
        }
        let is_held = |type_: &Type| is_closure_type(type_) || matches!(type_, Type::Dyn(_));
        let has_held = type_arguments.values().any(is_held);
        let mut declared_bounds = Vec::new();
        for scope in scopes {
            let declared = match self.bounds.get(&scope) {
                Some(declared) => declared.clone(),
                None => {
                    let level = ErrorLevel::Detailed;
                    let declared = definitions.scope_bounds(&scope, self.knowns, level)?;
                    let declared = Rc::new(declared);
                    self.bounds.insert(scope, declared.clone());
                    declared
                }
            };
            declared_bounds.push(declared);
        }
        // Only the lifetime bounds matter unless something is held to the others.
        let bounds: &[Rc<Bounds>] = if has_held { &declared_bounds } else { &[] };

        let types = &self.types;
        let mut lifetimes = HashMap::from([(Region::Static, types.static_region)]);
        lifetimes.extend(trait_lifetimes);
        // The lifetime arguments that are written for the function say what its lifetime
        // parameters are in this call. The compiler only lets them be written if no
        // lifetime of the function is for each call to choose.
        let written_lifetimes = written_arguments.iter().filter_map(|pair| match pair {
            (Parameter::Lifetime(parameter), ParameterValue::Region(region)) => {
                let region = region.region();
                let is_written = !matches!(region, Region::Erased | Region::ObjectDefault)
                    && region != &Region::Param(parameter.clone());
                is_written.then_some((parameter, region))
            }
            _ => None,
        });
        for (parameter, region) in written_lifetimes {
            let region = types.written_region(region)?;
            if let Some(vid) = as_vid(&region) {
                lifetimes.insert(Region::Param(parameter.clone()), vid);
            }
        }
        let mut instantiate =
            Instantiate::new(&types.vids, &types.adts, &mut lifetimes, &type_arguments);
        // An associated type in the signature is what the type arguments of this use make
        // it.
        let parameters: Vec<Type> = signature
            .arguments()
            .iter()
            .map(|type_| types.normalize(&instantiate.try_map_type(type_)?))
            .collect::<Result<_>>()?;
        let return_type = types.normalize(&instantiate.try_map_type(signature.return_type())?)?;
        let self_type = match &self_type {
            Some(self_type) => Some(types.normalize(&instantiate.try_map_type(self_type)?)?),
            None => None,
        };
        // The `Self` this use has is the type the function is named through, with the
        // lifetimes that is written with. In a trait, `Self` is a parameter.
        let mut same = Relations::default();
        if let Some(written_self) = &written.self_type {
            let trait_self = match callee.impl_or_trait_params() {
                Some(parameters) if is_of_trait => parameters.params().first(),
                _ => None,
            };
            let trait_self = trait_self
                .and_then(Parameter::as_type)
                .and_then(|parameter| type_arguments.get(parameter));
            if let Some(used_self) = self_type.as_ref().or(trait_self) {
                let written_self = types.normalize(&types.written(written_self)?)?;
                relate(
                    &types.adts,
                    used_self,
                    &written_self,
                    Variance::Invariant,
                    &mut same,
                )?;
            }
        }
        let mut declared = Vec::new();
        for bound in declared_bounds.iter().flat_map(|bounds| bounds.items()) {
            match bound {
                Bound::Region {
                    longer, shorter, ..
                } => {
                    let longer = instantiate.try_map_region(longer)?;
                    let shorter = instantiate.try_map_region(shorter)?;
                    declared.extend(as_vid(&longer).zip(as_vid(&shorter)));
                }
                Bound::Type {
                    type_: bounded,
                    requirements,
                    ..
                } => {
                    for shorter in requirements.iter().filter_map(Requirement::as_outlives) {
                        let shorter = instantiate.try_map_region(shorter)?;
                        let bounded = instantiate.try_map_type(bounded)?;
                        if let Some(shorter) = as_vid(&shorter) {
                            let longer = regions_in(&bounded);
                            declared.extend(longer.into_iter().map(|longer| (longer, shorter)));
                        }
                    }
                }
                Bound::AssociatedType { .. } => {}
            }
        }
        let mut closures = Vec::new();
        // What a trait object says the arguments of its trait are is what the function
        // uses it with. `linked` are regions that are the same, as `(longer, shorter)` both
        // ways round.
        let mut linked = same.pairs;
        if let Some((called, values)) = &object {
            let said = called
                .trait_()
                .params()
                .iter()
                .filter_map(|value| match value {
                    ParameterValue::Type(type_) => Some(type_),
                    ParameterValue::Region(_) | ParameterValue::Const(_) => None,
                });
            let said: Vec<&Type> = said.collect();
            let is_same = Some(called.trait_().trait_().trait_path())
                == callee
                    .trait_instance()
                    .map(|trait_| trait_.trait_().trait_path());
            if is_same && said.len() == values.len() {
                for (value, said) in values.iter().zip(said) {
                    let mut relations = Relations::default();
                    relate(
                        &types.adts,
                        value,
                        said,
                        Variance::Invariant,
                        &mut relations,
                    )?;
                    linked.extend(relations.pairs);
                }
            } else if said.iter().any(|type_| !regions_in(type_).is_empty()) {
                bail!(unsupported(format_args!(
                    "a call of a method of another trait on the trait object `{called}`"
                )));
            }
        }
        let bounds: Vec<&Bound> = bounds.iter().flat_map(|bounds| bounds.items()).collect();
        for bound in &bounds {
            let Bound::Type {
                type_: Type::Parameter(parameter),
                requirements,
                ..
            } = bound
            else {
                continue;
            };
            if let Some(Type::Dyn(used)) = type_arguments.get(parameter) {
                let used_path = used.trait_().trait_().trait_path();
                let used_regions: Vec<RegionVid> = used
                    .trait_()
                    .params()
                    .iter()
                    .filter_map(|value| match value {
                        ParameterValue::Type(type_) => Some(regions_in(type_)),
                        ParameterValue::Region(_) | ParameterValue::Const(_) => None,
                    })
                    .flatten()
                    .collect();
                for trait_ in requirements.iter().filter_map(Requirement::as_trait) {
                    if trait_.params().is_empty() || used_regions.is_empty() {
                        continue;
                    }
                    if trait_.trait_().trait_path() != used_path {
                        bail!(unsupported(format_args!(
                            "the trait object `{used}` used through a bound on another trait"
                        )));
                    }
                    let values = trait_.params().iter().zip(used.trait_().params());
                    for (value, said) in values {
                        let (ParameterValue::Type(value), ParameterValue::Type(said)) =
                            (value, said)
                        else {
                            continue;
                        };
                        let value = types.normalize(&instantiate.try_map_type(value)?)?;
                        let mut relations = Relations::default();
                        relate(
                            &types.adts,
                            &value,
                            said,
                            Variance::Invariant,
                            &mut relations,
                        )?;
                        linked.extend(relations.pairs);
                    }
                }
                continue;
            }
            let closure = type_arguments.get(parameter);
            let Some(closure) = closure.filter(|type_| is_closure_type(type_)) else {
                continue;
            };
            for trait_ in requirements.iter().filter_map(Requirement::as_trait) {
                let path = trait_.trait_().trait_path();
                if !WELL_KNOWN.traits.all_fn_traits.contains(path) {
                    continue;
                }
                let [ParameterValue::Type(arguments)] = trait_.params() else {
                    continue;
                };
                let (arguments, elided_arguments) = instantiate.noting_elided(arguments)?;
                let arguments = types.normalize(&arguments)?;
                // `F: Fn(A) -> R` says what is returned in a bound of its own.
                let output = bounds.iter().find_map(|bound| match bound {
                    Bound::AssociatedType {
                        projection, value, ..
                    } => {
                        let is_output = projection.ident() == "Output"
                            && projection.self_type() == &Type::Parameter(parameter.clone());
                        is_output.then_some(value)
                    }
                    Bound::Type { .. } | Bound::Region { .. } => None,
                });
                let (output, elided_output) = match output {
                    Some(output) => {
                        let (output, elided) = instantiate.noting_elided(output)?;
                        (Some(types.normalize(&output)?), elided)
                    }
                    None => (None, Vec::new()),
                };
                closures.push(ClosureBound {
                    closure: closure.clone(),
                    arguments,
                    output,
                    elided_arguments,
                    elided_output,
                });
            }
        }
        Ok(Some(Signature {
            parameters,
            return_type,
            self_type,
            declared,
            closures,
            linked,
        }))
    }

    /// A call relates the regions of its arguments and of its result the way the signature
    /// of the callee says, and has to keep the bounds the callee relies on: the ones it
    /// declares, and the ones that follow from its types being types at all.
    fn call(
        &mut self,
        id: NodeId,
        callee: &FunctionDefinition,
        written: &WrittenGenerics,
        arguments: &[Operand],
        destination: &Type,
    ) -> Result<()> {
        let Some(signature) = self.signature(callee, written)? else {
            let variant = match callee.implementation() {
                // `Some(x)` and `Wrapper(x)` are calls as well.
                FunctionImplementation::StructConstructor(_) => 0,
                FunctionImplementation::VariantConstructor(variant) => variant.index(),
                // The value to drop is behind a raw pointer, of which nothing is checked.
                FunctionImplementation::DropCode(_) => return Ok(()),
                FunctionImplementation::Closure(_) => {
                    return self.call_closure(id, callee, arguments, destination);
                }
                _ => bail!(unsupported(
                    "a call of a function that has no declared signature"
                )),
            };
            return self.construct(id, destination, variant, 0, arguments);
        };
        let Signature {
            parameters,
            return_type,
            self_type,
            declared,
            closures,
            linked,
        } = signature;
        for (longer, shorter) in linked {
            self.subset(id, longer, shorter);
        }

        let trait_path = callee
            .trait_instance()
            .map(|trait_| trait_.trait_().trait_path());
        let is_fn_trait =
            trait_path.is_some_and(|path| WELL_KNOWN.traits.all_fn_traits.contains(path));
        if is_fn_trait
            && let ([receiver, rest @ ..], [self_parameter, tuple]) =
                (arguments, parameters.as_slice())
        {
            // A closure is called by the function that is its body, not through the trait.
            let called = match self_parameter {
                Type::Ref(receiver) => receiver.target(),
                type_ => type_,
            };
            if is_closure_type(called) {
                bail!(unsupported(
                    "a call of a closure through a method of its trait"
                ));
            }
            // A method of the `Fn` traits is declared as taking its arguments as one tuple,
            // and is called with them spread out.
            self.flow(id, &receiver.place, self_parameter)?;
            let mut spread = Vec::new();
            for argument in rest {
                spread.push(self.types.of_place(&argument.place)?);
            }
            let spread = Type::Tuple(TupleType::new(spread));
            self.relate(id, &spread, tuple, Variance::Covariant)?;
            // A lifetime that is left out in what a bound like `F: Fn(&u32) -> &u32` says
            // is returned is one of the arguments, whichever they are in this call.
            for shorter in regions_in(&return_type) {
                if self
                    .types
                    .universal
                    .borrow()
                    .values()
                    .any(|vid| *vid == shorter)
                {
                    continue;
                }
                for longer in regions_in(tuple) {
                    self.subset(id, longer, shorter);
                }
            }
        } else {
            if parameters.len() != arguments.len() {
                bail!(
                    ErrorLevel::Detailed,
                    "borrow check met a call of `{}` with {} arguments, \
                    which is declared with {}",
                    callee.ident(),
                    arguments.len(),
                    parameters.len()
                );
            }
            for (argument, parameter) in arguments.iter().zip(&parameters) {
                self.flow(id, &argument.place, parameter)?;
            }
        }

        for closure in &closures {
            self.hold_closure(id, closure)?;
        }
        let mut bounds = declared;
        for type_ in parameters.iter().chain([&return_type]).chain(&self_type) {
            self.types.implied_outlives(type_, &mut bounds)?;
        }
        for (longer, shorter) in bounds {
            self.subset(id, longer, shorter);
        }
        self.result(id, &return_type, destination)
    }

    /// What the body of the closure or closure-like function `function` needs of the
    /// lifetimes its caller chooses.
    fn closure_requirements(
        &self,
        function: &FunctionDefinition,
    ) -> Result<Vec<(ClosureRegion, ClosureRegion)>> {
        let definitions = self.types.adts.definitions();
        let package = function.fn_scope_path().package_id();
        if !definitions.package_config(package)?.borrow_check {
            bail!(unsupported(
                "a closure of a package that is not borrow checked"
            ));
        }
        let body = function.lowered_body(definitions, ErrorLevel::Detailed)?;
        Ok(body.closure_requirements().to_vec())
    }

    /// What the body of a closure of type `closure` needs of the lifetimes its caller
    /// chooses. `None` if the type is not a closure.
    fn requirements_of(
        &self,
        closure: &Type,
    ) -> Result<Option<Vec<(ClosureRegion, ClosureRegion)>>> {
        if !is_closure_type(closure) {
            return Ok(None);
        }
        let Some((path, _, _)) = adt_parts(closure) else {
            return Ok(None);
        };
        let closure = self.types.adts.closure(path)?;
        // The function that is the body, and not one that passes the call on to it.
        let function = match closure.kind {
            ClosureKind::Fn => closure.fn_,
            ClosureKind::FnMut => closure.fn_mut,
            ClosureKind::FnOnce => Some(closure.fn_once),
        };
        let Some(function) = function else {
            bail!(
                ErrorLevel::Detailed,
                "borrow check met the closure `{path}` with no function for its body"
            );
        };
        Ok(Some(self.closure_requirements(&function)?))
    }

    /// A call of a closure, or of another function that is made up with no signature
    /// written for it.
    ///
    /// Its body was checked with every lifetime of what it captures, takes and returns
    /// left for the caller to choose, and says what it needs of them. This call chooses
    /// regions of its own for what the closure takes and returns, and holds to that.
    fn call_closure(
        &mut self,
        id: NodeId,
        callee: &FunctionDefinition,
        arguments: &[Operand],
        destination: &Type,
    ) -> Result<()> {
        let requirements = self.closure_requirements(callee)?;
        let declared = callee.fn_type();
        let ([receiver, rest @ ..], [_, parameters @ ..]) = (arguments, declared.arguments())
        else {
            bail!(
                ErrorLevel::Detailed,
                "borrow check met a call of a closure with nothing to call"
            );
        };
        if rest.len() != parameters.len() {
            bail!(
                ErrorLevel::Detailed,
                "borrow check met a call of a closure with {} arguments, which takes {}",
                rest.len(),
                parameters.len()
            );
        }
        let receiver = self.types.of_place(&receiver.place)?;
        let (receiver, captured) = match &receiver {
            Type::Ref(receiver) => (as_vid(receiver.region()), receiver.target()),
            type_ => (None, type_),
        };
        let fresh = |types: &PlaceTypes<'_>, type_: &Type| {
            types.normalize(&types.vids.renumber(&types.adts, type_)?)
        };
        let mut taken = Vec::new();
        for (argument, parameter) in rest.iter().zip(parameters) {
            let parameter = fresh(&self.types, parameter)?;
            self.flow(id, &argument.place, &parameter)?;
            taken.extend(regions_in(&parameter));
        }
        let returned = fresh(&self.types, declared.return_type())?;
        let regions = ClosureRegions {
            captured: regions_in(captured),
            receiver,
            arguments: taken,
            returned: regions_in(&returned),
        };
        for (longer, shorter) in &requirements {
            let longer = self.closure_region(&regions, longer)?;
            let shorter = self.closure_region(&regions, shorter)?;
            if let (Some(longer), Some(shorter)) = (longer, shorter) {
                self.subset(id, longer, shorter);
            }
        }
        self.result(id, &returned, destination)
    }

    /// The region that a lifetime the body of a closure cannot choose is here. `None` for
    /// the lifetime of a receiver where the closure is not used through one.
    fn closure_region(
        &self,
        regions: &ClosureRegions,
        region: &ClosureRegion,
    ) -> Result<Option<RegionVid>> {
        let found = match region {
            ClosureRegion::Captured(index) => regions.captured.get(*index).copied(),
            ClosureRegion::Receiver => return Ok(regions.receiver),
            ClosureRegion::Argument(index) => regions.arguments.get(*index).copied(),
            ClosureRegion::Returned(index) => regions.returned.get(*index).copied(),
            ClosureRegion::Named(region) => self.types.universal_vid(region),
        };
        match found {
            Some(found) => Ok(Some(found)),
            None => Err(unsupported(
                "a lifetime of a closure that its caller cannot find",
            )),
        }
    }

    /// A closure is given to a function that is declared with a bound like
    /// `F: FnMut(&'a u32) -> R` on its type: that is what the function calls it with.
    ///
    /// The closure is held here to what its body needs, with the lifetimes of the bound
    /// for those of what it takes and returns. A lifetime that is left out in the bound
    /// is not one the caller of the function has a say in: each call of the closure
    /// chooses it. All that such a call takes for granted is that what the closure returns
    /// can borrow from what it is given, so the body may need that and nothing else of
    /// such a lifetime.
    fn hold_closure(&mut self, id: NodeId, bound: &ClosureBound) -> Result<()> {
        let Some(requirements) = self.requirements_of(&bound.closure)? else {
            return Ok(());
        };
        let Type::Tuple(arguments) = &bound.arguments else {
            bail!(unsupported(format_args!(
                "a closure that a bound says is called with `{}`",
                bound.arguments
            )));
        };
        let types = &self.types;
        let returned =
            types
                .adts
                .closure_return(&types.vids, types.static_region, &bound.closure)?;
        let returned = match returned {
            Some(returned) => types.normalize(&returned)?,
            None => Type::UNIT,
        };
        let regions = ClosureRegions {
            captured: regions_in(&bound.closure),
            receiver: None,
            arguments: arguments.fields().iter().flat_map(regions_in).collect(),
            returned: regions_in(&returned),
        };
        // What the bound says is returned is what the closure returns.
        let mut elided_returned = Vec::new();
        if let Some(output) = &bound.output {
            let mut relations = Relations::default();
            let invariant = Variance::Invariant;
            relate(&types.adts, &returned, output, invariant, &mut relations)?;
            for (longer, shorter) in relations.pairs {
                if bound.elided_output.contains(&shorter) {
                    elided_returned.push(longer);
                }
                self.subset(id, longer, shorter);
            }
        }
        for (longer, shorter) in &requirements {
            let is_received = |region: &ClosureRegion| region == &ClosureRegion::Receiver;
            if is_received(longer) || is_received(shorter) {
                continue;
            }
            let longer = self.closure_region(&regions, longer)?;
            let shorter = self.closure_region(&regions, shorter)?;
            let (Some(longer), Some(shorter)) = (longer, shorter) else {
                continue;
            };
            let is_longer_elided = bound.elided_arguments.contains(&longer);
            let is_shorter_returned = elided_returned.contains(&shorter);
            if is_longer_elided && is_shorter_returned {
                continue;
            }
            if is_longer_elided {
                bail!(Error::new_spanless_with_secondary(
                    ErrorId::BorrowedDataEscapes,
                    "borrowed data escapes outside of closure",
                    "an argument of the closure is kept after the closure returns",
                    ErrorLevel::Detailed,
                ));
            }
            if is_shorter_returned || bound.elided_arguments.contains(&shorter) {
                bail!(Error::new_spanless_with_secondary(
                    ErrorId::LifetimeMayNotLiveLongEnough,
                    "lifetime may not live long enough",
                    "the closure is called with a lifetime that this may not outlive",
                    ErrorLevel::Detailed,
                ));
            }
            self.subset(id, longer, shorter);
        }
        Ok(())
    }

    /// What a call at `id` returns, which is of type `returned`, goes to a place of type
    /// `destination`.
    fn result(&mut self, id: NodeId, returned: &Type, destination: &Type) -> Result<()> {
        for (longer, shorter) in self.pairs(id, returned, destination, Variance::Covariant)? {
            self.results.insert((id, shorter));
            self.subset(id, longer, shorter);
        }
        Ok(())
    }

    /// A call of a function pointer.
    ///
    /// The type of the pointer says less than a declared signature does: which lifetimes
    /// of its arguments are the same, and which of them is the one of the result, is not
    /// kept in it. So every call chooses a region of its own for each lifetime in the
    /// arguments, as a call of `for<'a> fn(&'a u32)` may, and whatever is borrowed for any
    /// of them is taken to be borrowed by the result as well.
    ///
    /// That is not all there is to a lifetime that the pointer is not free to be called
    /// with anything for: one that is named where the pointer is declared, or that the
    /// function behind it wants more of. Those are found at the end, and the region the
    /// call chose is then made the same as the one of the type: see [`Self::finish`].
    fn call_pointer(
        &mut self,
        id: NodeId,
        pointer: &Operand,
        arguments: &[Operand],
        destination: &Type,
    ) -> Result<()> {
        let type_ = self.types.of_place(&pointer.place)?;
        let Type::Fn(function) = &type_ else {
            bail!(unsupported(format_args!(
                "a call of a value of type `{type_}`"
            )));
        };
        if function.arguments().len() != arguments.len() {
            bail!(
                ErrorLevel::Detailed,
                "borrow check met a call of a `{type_}` with {} arguments",
                arguments.len()
            );
        }
        let mut choose = Choose {
            vids: &self.types.vids,
            adts: &self.types.adts,
            chosen: Vec::new(),
        };
        let parameters: Vec<Type> = function
            .arguments()
            .iter()
            .map(|type_| choose.try_map_type(type_))
            .collect::<Result<_>>()?;
        let chosen = choose.chosen;
        for (argument, parameter) in arguments.iter().zip(&parameters) {
            self.flow(id, &argument.place, parameter)?;
        }
        for (chosen, original) in &chosen {
            self.pointer_calls.push((id, *chosen, *original));
        }
        // The result is what the type says it is, and whatever the arguments are.
        let returned = self
            .types
            .vids
            .renumber(&self.types.adts, function.return_type())?;
        self.relate(id, function.return_type(), &returned, Variance::Covariant)?;
        for shorter in regions_in(&returned) {
            for (longer, _) in &chosen {
                self.subset(id, *longer, shorter);
            }
        }
        self.result(id, &returned, destination)
    }

    /// A function is used as a value, which goes to a place of type `destination`.
    ///
    /// The signature of the function is related to the type of the pointer as any two
    /// types are. What that does not say is whether the function can be called with any
    /// lifetime at all in an argument, which is how a call of the pointer treats it. It
    /// cannot if the lifetime is in the arguments twice, or if the function declares a
    /// bound on it: then a call has to choose the same region every time, and the lifetime
    /// is noted as fixed.
    fn function_pointer(
        &mut self,
        id: NodeId,
        callee: &FunctionDefinition,
        destination: &Type,
    ) -> Result<()> {
        let (parameters, return_type) = match self.signature(callee, &WrittenGenerics::default())? {
            Some(signature) => {
                for (longer, shorter) in signature.declared {
                    self.fixed.extend([longer, shorter]);
                    self.subset(id, longer, shorter);
                }
                (signature.parameters, signature.return_type)
            }
            None => {
                // `Some` and `Wrapper` are functions from the fields to the value.
                let variant = match callee.implementation() {
                    FunctionImplementation::StructConstructor(_) => 0,
                    FunctionImplementation::VariantConstructor(variant) => variant.index(),
                    _ => bail!(unsupported(
                        "a function that has no declared signature used as a value"
                    )),
                };
                let made = callee.fn_type().return_type();
                let made = self.types.vids.renumber(&self.types.adts, made)?;
                let mut fields = Vec::new();
                for index in 0..callee.fn_type().arguments().len() {
                    fields.push(self.types.field(&made, variant, index)?);
                }
                (fields, made)
            }
        };
        let mut met = HashSet::new();
        for region in parameters.iter().flat_map(regions_in) {
            if !met.insert(region) {
                self.fixed.push(region);
            }
        }
        let is_unsafe = callee.fn_type().is_unsafe();
        let function = Type::Fn(FnType::new(parameters, return_type).with_unsafe(is_unsafe));
        self.relate(id, &function, destination, Variance::Covariant)
    }

    /// A struct, a variant of an enum or a union of type `type_` is made of `operands`,
    /// which are its fields in the order they are declared, from the field `first` on.
    fn construct(
        &mut self,
        id: NodeId,
        type_: &Type,
        variant: usize,
        first: usize,
        operands: &[Operand],
    ) -> Result<()> {
        for (index, operand) in operands.iter().enumerate() {
            let field = self.types.field(type_, variant, first + index)?;
            self.flow(id, &operand.place, &field)?;
        }
        Ok(())
    }

    /// The value at `source` goes to a place of type `destination`.
    fn flow(&mut self, id: NodeId, source: &Place, destination: &Type) -> Result<()> {
        let source = self.types.of_place(source)?;
        self.relate(id, &source, destination, Variance::Covariant)
    }

    fn relate(&mut self, id: NodeId, from: &Type, to: &Type, variance: Variance) -> Result<()> {
        for (longer, shorter) in self.pairs(id, from, to, variance)? {
            self.subset(id, longer, shorter);
        }
        Ok(())
    }

    /// What using a value of type `from` as one of type `to` at `id` asks of their
    /// regions, as `(longer, shorter)`.
    fn pairs(
        &mut self,
        id: NodeId,
        from: &Type,
        to: &Type,
        variance: Variance,
    ) -> Result<Vec<(RegionVid, RegionVid)>> {
        let mut relations = Relations::default();
        relate(&self.types.adts, from, to, variance, &mut relations)?;
        let edges = relations.pointer_pairs.into_iter();
        self.pointer_edges
            .extend(edges.map(|(longer, shorter)| (longer, shorter, id)));
        Ok(relations.pairs)
    }

    fn subset(&mut self, id: NodeId, longer: RegionVid, shorter: RegionVid) {
        if longer == shorter {
            return;
        }
        self.facts
            .subset_base
            .push((longer.into(), shorter.into(), Point::mid(id)));
    }

    /// A place is borrowed, and the reference goes to a place of type `destination`.
    fn borrow(&mut self, id: NodeId, borrow: Borrow<'_>, destination: &Type) -> Result<()> {
        let Borrow {
            place,
            target,
            is_mutable,
            reserved_for,
            span,
        } = borrow;
        let kind = if is_mutable {
            AccessKind::MutBorrow
        } else {
            AccessKind::SharedBorrow
        };
        self.access_typed(id, &place, Depth::Deep, kind, span)?;

        let region = self.types.vids.fresh();
        if self.is_tracked(&place)? {
            let kind = match (is_mutable, reserved_for) {
                (false, _) => LoanKind::Shared,
                (true, None) => LoanKind::Mut,
                (true, Some(_)) => LoanKind::Reserved,
            };
            let parents = self.parents(&place)?;
            let loan = self.new_loan(id, &place.place, parents, kind, region, span);
            if let Some(temporary) = reserved_for {
                self.two_phase.push((loan, temporary.clone()));
            }
        }
        self.reborrow(id, &place, region)?;

        let Type::Ref(destination) = destination else {
            bail!(unsupported(format_args!(
                "a borrow that goes to a place of type `{destination}`"
            )));
        };
        match region_of(&Type::Ref(destination.clone())) {
            Some(destination) => self.subset(id, region, destination),
            None => bail!(unsupported("a reference that the checker gave no region")),
        }
        let variance = if is_mutable {
            Variance::Invariant
        } else {
            Variance::Covariant
        };
        self.relate(id, &target, destination.target(), variance)
    }

    fn new_loan(
        &mut self,
        id: NodeId,
        place: &Place,
        parents: Vec<Parent>,
        kind: LoanKind,
        origin: RegionVid,
        span: &Span,
    ) -> usize {
        let loan = self.loans.len();
        self.loans.push(Loan {
            place: place.clone(),
            parents,
            kind,
            origin,
            span: span.clone(),
        });
        self.facts
            .loan_issued_at
            .push((origin.into(), LoanId(loan), Point::mid(id)));
        loan
    }

    /// What each projection of `place` goes into.
    fn parents(&self, place: &TypedPlace) -> Result<Vec<Parent>> {
        let mut parents = Vec::with_capacity(place.place.projections.len());
        for (index, projection) in place.place.projections.iter().enumerate() {
            let parent = match projection {
                Projection::Field { .. } => self.types.parent(place.parent(index), self.knowns)?,
                _ => Parent::default(),
            };
            parents.push(parent);
        }
        Ok(parents)
    }

    /// Whether a borrow of `place` is a loan worth following.
    ///
    /// Not behind a shared reference: nothing can be done to what is there that the borrow
    /// would forbid, and the reference itself is kept alive by [`Self::reborrow`]. Not behind
    /// a raw pointer either.
    fn is_tracked(&self, place: &TypedPlace) -> Result<bool> {
        for (index, projection) in place.place.projections.iter().enumerate() {
            let is_tracked = match projection {
                Projection::Field { .. } | Projection::BoxDeref => true,
                Projection::Deref => match place.parent(index) {
                    Type::Ref(reference) => reference.is_mutable(),
                    Type::Pointer(_) => false,
                    type_ => bail!(unsupported(format_args!(
                        "a borrow behind a value of type `{type_}`"
                    ))),
                },
                Projection::Index(_) => bail!(
                    ErrorLevel::Detailed,
                    "borrow check met a place that indexes, which lowering does not make"
                ),
            };
            if !is_tracked {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// A borrow of something behind a reference must not outlive that reference.
    fn reborrow(&mut self, id: NodeId, place: &TypedPlace, region: RegionVid) -> Result<()> {
        for (index, projection) in place.place.projections.iter().enumerate().rev() {
            if !matches!(projection, Projection::Deref) {
                continue;
            }
            let reference = match place.parent(index) {
                Type::Ref(reference) => reference,
                Type::Pointer(_) => break,
                type_ => bail!(unsupported(format_args!(
                    "a borrow behind a value of type `{type_}`"
                ))),
            };
            let is_mutable = reference.is_mutable();
            match region_of(&Type::Ref(reference.clone())) {
                Some(through) => self.subset(id, through, region),
                None => bail!(unsupported("a reference that the checker gave no region")),
            }
            // A shared reference can be copied out, so whatever leads to it does not have
            // to stay.
            if !is_mutable {
                break;
            }
        }
        Ok(())
    }

    /// A pattern is matched against `source`: it reads what it has to look at to decide,
    /// and if it matches, every binding takes or borrows its part of the value.
    fn bind(&mut self, id: NodeId, pattern: &Pattern, source: &Operand) -> Result<()> {
        self.use_place(id, &source.place, &source.span)?;
        let place = self.types.typed(&source.place)?;
        let matched = Matched {
            type_: place.type_().clone(),
            place,
            is_exact: true,
        };
        let mut parts = PatternParts::default();
        self.pattern_parts(pattern, matched, &mut parts)?;
        // All the patterns of a `match` look at one value, and a borrow that forbids it is
        // one error, so what is blamed is the value and not each pattern.
        for test in parts.tests {
            self.access_typed(id, &test.place, test.depth, AccessKind::Copy, &source.span)?;
        }
        for binding in parts.bindings {
            self.define(id, &binding.local)?;
            let Matched { place, type_, .. } = binding.matched;
            let Some(local_type) = self.types.locals.get(&binding.local).cloned() else {
                bail!(
                    ErrorLevel::Detailed,
                    "borrow check met a binding that the body does not declare"
                );
            };
            match binding.by_ref_mutability {
                Some(is_mutable) => self.borrow(
                    id,
                    Borrow {
                        place,
                        target: type_,
                        is_mutable,
                        reserved_for: None,
                        span: &binding.span,
                    },
                    &local_type,
                )?,
                None => {
                    let kind = if self.binding_is_copy(&binding.matched_type) {
                        AccessKind::Copy
                    } else {
                        AccessKind::Move
                    };
                    self.access_typed(id, &place, Depth::Deep, kind, &binding.span)?;
                    self.relate(id, &type_, &local_type, Variance::Covariant)?;
                }
            }
        }
        Ok(())
    }

    /// `outer` is the binding of `name @ subpattern`, and `inner` are the bindings of the
    /// subpattern: they take or borrow the same value, or parts of it, all at once.
    ///
    /// Polonius cannot see this. A loan only forbids what comes after it, and these all
    /// happen in one node.
    fn check_bindings_of_one_value(&self, outer: &Binding, inner: &[Binding]) -> Result<()> {
        let level = ErrorLevel::Detailed;
        let is_moved = |binding: &Binding| {
            binding.by_ref_mutability.is_none() && !self.binding_is_copy(&binding.matched_type)
        };
        let with_mode = |by_ref_mutability: Option<bool>| -> Vec<&Binding> {
            inner
                .iter()
                .filter(|binding| match by_ref_mutability {
                    Some(_) => binding.by_ref_mutability == by_ref_mutability,
                    None => is_moved(binding),
                })
                .collect()
        };
        let outer_name = outer.local.ident();
        let Some(outer_is_mutable) = outer.by_ref_mutability else {
            // A copy reads the value after the subpattern has borrowed it. `rustc` lets
            // that pass if the borrow is never used, which nothing here can tell.
            if !is_moved(outer) {
                let Some(borrow) = with_mode(Some(true)).into_iter().next() else {
                    return Ok(());
                };
                let place = match describe(&outer.matched.place.place, self.body) {
                    Some(place) => format!("`{place}`"),
                    None => "value".to_owned(),
                };
                bail!(
                    Error::new(
                        ErrorId::UseWhileBorrowed,
                        &outer.span,
                        format!("cannot use {place} because it was mutably borrowed"),
                        format!("use of borrowed {place}"),
                        level,
                    )
                    .with_detail(&borrow.span, format!("{place} is borrowed here"))
                );
            }
            // A move of what is moved again is not a matter of borrows.
            let borrows: Vec<_> = inner
                .iter()
                .filter(|binding| binding.by_ref_mutability.is_some())
                .collect();
            if borrows.is_empty() {
                return Ok(());
            }
            let mut error = Error::new(
                ErrorId::BorrowOfMovedValue,
                &outer.span,
                "borrow of moved value",
                format!("value moved into `{outer_name}` here"),
                level,
            );
            for binding in borrows {
                error = error.with_detail(&binding.span, "value borrowed here after move");
            }
            bail!(error);
        };
        let (mutable, shared, moved) = (
            with_mode(Some(true)),
            with_mode(Some(false)),
            with_mode(None),
        );
        let (id, message, conflicts) = if outer_is_mutable && !mutable.is_empty() {
            (
                ErrorId::MutableBorrowTwice,
                "cannot borrow value as mutable more than once at a time",
                mutable,
            )
        } else if outer_is_mutable && !shared.is_empty() {
            (
                ErrorId::ConflictingBorrow,
                "cannot borrow value as immutable because it is also borrowed as mutable",
                shared,
            )
        } else if !outer_is_mutable && !mutable.is_empty() {
            (
                ErrorId::ConflictingBorrow,
                "cannot borrow value as mutable because it is also borrowed as immutable",
                mutable,
            )
        } else if !moved.is_empty() {
            (
                ErrorId::MoveWhileBorrowed,
                "cannot move out of value because it is borrowed",
                moved,
            )
        } else {
            return Ok(());
        };
        let label = |binding: &Binding| {
            let name = binding.local.ident();
            match binding.by_ref_mutability {
                Some(true) => format!("value is mutably borrowed by `{name}` here"),
                Some(false) => format!("value is borrowed by `{name}` here"),
                None => format!("value is moved into `{name}` here"),
            }
        };
        let mut error = Error::new(id, &outer.span, message, label(outer), level);
        for binding in conflicts {
            error = error.with_detail(&binding.span, label(binding));
        }
        bail!(error);
    }

    /// What is behind the reference that `matched` is.
    fn deref(&self, matched: &Matched) -> Result<Matched> {
        // The reference would have to outlive whatever borrows through it, and without a
        // place nothing says that it is gone through.
        if !matched.is_exact {
            bail!(unsupported(
                "a pattern that looks through a reference in a part of a slice"
            ));
        }
        let Some(target) = matched.type_.pointee() else {
            bail!(unsupported(format_args!(
                "a pattern that looks through a value of type `{}`",
                matched.type_
            )));
        };
        Ok(matched.project(Projection::Deref, target.clone()))
    }

    /// Collect what matching `pattern` against `matched` does: the reads that decide if it
    /// matches, and its bindings.
    ///
    /// The places mirror the projections that matching the pattern builds. The types are
    /// followed along, which a place alone does not allow: the type of a field of an enum
    /// takes knowing the variant, and the pattern is what says it.
    fn pattern_parts(
        &self,
        pattern: &Pattern,
        mut matched: Matched,
        out: &mut PatternParts,
    ) -> Result<()> {
        for _ in 0..pattern.peeled_reference_count() {
            matched = self.deref(&matched)?;
        }
        match pattern.kind() {
            PatternKind::NewBinding(binding) => {
                let first_inner = out.bindings.len();
                if let Some(subpattern) = binding.subpattern() {
                    self.pattern_parts(subpattern, matched.clone(), out)?;
                }
                let binding = Binding {
                    local: binding.local_id().clone(),
                    by_ref_mutability: binding.by_ref_mutability(),
                    matched_type: pattern.type_.clone(),
                    span: pattern.syn_repr.span().into_owned(),
                    matched,
                };
                self.check_bindings_of_one_value(&binding, &out.bindings[first_inner..])?;
                out.bindings.push(binding);
            }
            PatternKind::StructOrVariant(struct_) => {
                let variant = match &struct_.definition {
                    // Which variant is there is read from the value itself.
                    StructVariantOrUnionDefinition::Variant(variant) => {
                        out.tests.push(matched.test(Depth::Shallow));
                        variant.index()
                    }
                    StructVariantOrUnionDefinition::Struct(_)
                    | StructVariantOrUnionDefinition::Union(_) => 0,
                };
                for field in struct_.fields.fields() {
                    let index = field.field_definition.index();
                    let name = field.field_definition.ident().cloned();
                    let type_ = self.types.field(&matched.type_, variant, index)?;
                    let field_matched = matched.project(Projection::Field { index, name }, type_);
                    self.pattern_parts(&field.pattern, field_matched, out)?;
                }
            }
            PatternKind::Tuple(tuple) => {
                for (index, field) in tuple.fields.iter().enumerate() {
                    let type_ = match &matched.type_ {
                        Type::Tuple(tuple) => tuple.fields().get(index),
                        _ => None,
                    };
                    let Some(type_) = type_.cloned() else {
                        bail!(unsupported(format_args!(
                            "a tuple pattern matched with `{}`",
                            matched.type_
                        )));
                    };
                    let field_matched =
                        matched.project(Projection::Field { index, name: None }, type_);
                    self.pattern_parts(field, field_matched, out)?;
                }
            }
            PatternKind::Or(or) => {
                for case in &or.cases {
                    self.pattern_parts(case, matched.clone(), out)?;
                }
            }
            PatternKind::Parenthesized(parenthesized) => {
                self.pattern_parts(&parenthesized.inner, matched, out)?
            }
            PatternKind::Reference(reference) => {
                self.pattern_parts(&reference.inner, self.deref(&matched)?, out)?
            }
            PatternKind::Slice(slice) => {
                let (item, length) = match &matched.type_ {
                    Type::Array(array) => (array.item().clone(), array.length_value()),
                    // How long a slice is decides if the pattern matches.
                    Type::Slice(slice) => {
                        out.tests.push(matched.test(Depth::Shallow));
                        (slice.item().clone(), None)
                    }
                    type_ => bail!(unsupported(format_args!(
                        "a slice pattern matched with `{type_}`"
                    ))),
                };
                for (position, element) in slice.elements.iter().enumerate() {
                    let element_matched = if slice.is_rest(position) {
                        // The elements left over, as many as there are: an array of them,
                        // or a slice if what is matched is one. A rest that binds nothing
                        // is not given a type of its own, and none is asked for: it gets
                        // the one of the whole value.
                        let type_ = match (&matched.type_, &element.type_) {
                            (Type::Array(_), Type::Array(rest)) => {
                                ArrayType::new(item.clone(), rest.length().clone()).into()
                            }
                            (type_, _) => type_.clone(),
                        };
                        matched.part(type_)
                    } else {
                        match slice.static_element_index(position, length) {
                            Some(index) => {
                                matched.project(Projection::unnamed_field(index), item.clone())
                            }
                            None => matched.part(item.clone()),
                        }
                    };
                    self.pattern_parts(element, element_matched, out)?;
                }
            }
            // The value is compared with another one.
            PatternKind::Const(_) | PatternKind::Literal(_) | PatternKind::Range(_) => {
                out.tests.push(matched.test(Depth::Deep));
            }
            PatternKind::Rest(_) | PatternKind::Wild(_) => {}
        }
        Ok(())
    }

    fn finish(mut self, cfg: &Cfg<'_>) -> Result<BodyFacts> {
        self.settle_pointer_calls(cfg)?;
        self.activate_two_phase_loans()
            .or_err_span(self.body.primary_span())?;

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
                if forbids(&self.loans[loan], loan, access)? {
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

        for (local, drop_regions) in &self.drop_regions {
            let variable = self.variable(local)?;
            self.facts.path_is_var.push((Path(variable.0), variable));
            for region in drop_regions {
                self.facts
                    .drop_of_var_derefs_origin
                    .push((variable, (*region).into()));
            }
        }

        let universal: HashMap<RegionVid, Region> = self
            .types
            .universal
            .take()
            .into_iter()
            .map(|(region, vid)| (vid, region))
            .collect();
        // Only what is known of the lifetimes themselves is of use, and `'static` outlives
        // them all.
        let static_region = self.types.static_region;
        let mut known = self.known;
        known.retain(|(longer, shorter)| {
            universal.contains_key(longer) && universal.contains_key(shorter)
        });
        known.extend(universal.keys().map(|region| (static_region, *region)));
        known.sort();
        known.dedup();
        for (longer, shorter) in known {
            self.facts
                .known_placeholder_subset
                .push((longer.into(), shorter.into()));
        }
        // A lifetime the body cannot choose holds a loan of its own, which nothing in the
        // body makes: where that loan turns up in another such lifetime, the first was
        // taken for the second.
        let mut regions_given: Vec<RegionVid> = universal.keys().copied().collect();
        regions_given.sort();
        for (index, region) in regions_given.into_iter().enumerate() {
            let loan = LoanId(self.loans.len() + index);
            self.facts.universal_region.push(region.into());
            self.facts.placeholder.push((region.into(), loan));
        }

        Ok(BodyFacts {
            drops: self.drops,
            universal,
            results: self.results,
            closure: self.closure,
            facts: self.facts,
            loans: self.loans,
            accesses: self.accesses,
            invalidations,
            uses: self.uses,
            regions,
        })
    }

    /// Decide which calls of function pointers were free to choose their lifetimes.
    ///
    /// A lifetime in the arguments of a function pointer type is fixed if something the
    /// body cannot choose depends on it: it is a lifetime of the signature of the body, or
    /// one a function that was made into a pointer is not general in. Whatever has to
    /// outlive a fixed lifetime in the arguments of a pointer is fixed as well: the pointer
    /// it belongs to may hold a function that the first one held.
    ///
    /// A call through a fixed lifetime has to use the region of the type, and not one of
    /// its own. And a pointer type that is declared to take any lifetime, as `fn(&u32)` is,
    /// cannot hold a function that only takes a fixed one.
    fn settle_pointer_calls(&mut self, cfg: &Cfg<'_>) -> Result<()> {
        let mut fixed: HashSet<RegionVid> = self.fixed.drain(..).collect();
        fixed.extend(self.types.universal.borrow().values());
        loop {
            let mut is_changed = false;
            for (longer, shorter, node) in &self.pointer_edges {
                if !fixed.contains(shorter) || !fixed.insert(*longer) {
                    continue;
                }
                is_changed = true;
                if self.types.vids.is_higher_ranked(*longer) {
                    let span = cfg.nodes()[node.index()].kind.span();
                    return Err(Error::new(
                        ErrorId::TypeMismatch,
                        span.unwrap_or(self.body.primary_span()),
                        "mismatched types",
                        "one type is more general than the other",
                        ErrorLevel::Detailed,
                    ));
                }
            }
            if !is_changed {
                break;
            }
        }
        for (node, chosen, original) in std::mem::take(&mut self.pointer_calls) {
            if fixed.contains(&original) {
                self.subset(node, chosen, original);
                self.subset(node, original, chosen);
            }
        }
        Ok(())
    }

    /// Decide where each two-phase loan stops being a reservation.
    ///
    /// That is where the temporary holding the reference is used, if there is exactly one
    /// such node: the place is accessed as by a `&mut` there, and a second loan takes over
    /// from the reservation. A temporary that is used in several nodes or in none is not
    /// what a two-phase borrow looks like, and the loan is an ordinary `&mut` from the start.
    fn activate_two_phase_loans(&mut self) -> Result<()> {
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
            let nodes = used_at.get(&self.variable(&temporary)?);
            let Some(&[activation]) = nodes.map(Vec::as_slice) else {
                self.loans[loan].kind = LoanKind::Mut;
                continue;
            };
            let place = self.loans[loan].place.clone();
            let parents = self.loans[loan].parents.clone();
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
            self.new_loan(activation, &place, parents, LoanKind::Mut, origin, &span);
        }
        Ok(())
    }
}

fn is_behind_raw_pointer(place: &TypedPlace) -> bool {
    let mut projections = place.place.projections.iter().enumerate();
    projections.any(|(index, projection)| {
        matches!(projection, Projection::Deref) && matches!(place.parent(index), Type::Pointer(_))
    })
}

/// Whether `loan`, at position `index`, forbids `access`.
fn forbids(loan: &Loan, index: usize, access: &Access) -> Result<bool> {
    if access.activates == Some(index) {
        return Ok(false);
    }
    // Reading is what a shared loan is for, and a reservation allows it until it is used.
    if !access.kind.is_write() && matches!(loan.kind, LoanKind::Shared | LoanKind::Reserved) {
        return Ok(false);
    }
    places_conflict(&loan.place, &loan.parents, &access.place, access.depth)
}
