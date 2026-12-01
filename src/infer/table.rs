use {
    super::fold::TypeMap,
    crate::{
        definitions::{ConstParameterValue, ParamMapping, UnknownConstParamValue},
        infer::VarOrigin,
        type_::{NumericType, Type, UnknownType, UnresolvedAssociatedType},
        type_check::UnknownFactory,
    },
    indexmap::IndexMap,
    std::collections::HashMap,
};

/// Identifies an inference variable, whichever kind it is. Type variables and const
/// variables take their ids from the same counter, so an id never means two things.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VarId(u64);

impl From<UnknownType> for VarId {
    fn from(value: UnknownType) -> Self {
        Self(value.id())
    }
}

impl From<UnknownConstParamValue> for VarId {
    fn from(value: UnknownConstParamValue) -> Self {
        Self(value.id())
    }
}

/// What an inference variable can turn out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarKind {
    /// Any type.
    General,
    /// An integer type: the type of an unsuffixed integer literal.
    Integer,
    /// A floating-point type: the type of an unsuffixed float literal.
    Float,
    /// A const value.
    Const,
}

/// Convert an unknown type to the inference table representation.
pub(super) fn type_variable(type_: &Type) -> Option<(VarId, VarKind)> {
    match type_ {
        Type::Unknown(unknown) => Some(((*unknown).into(), VarKind::General)),
        Type::Numeric(NumericType::UnknownInteger(unknown)) => {
            Some(((*unknown).into(), VarKind::Integer))
        }
        Type::Numeric(NumericType::UnknownFloat(unknown)) => {
            Some(((*unknown).into(), VarKind::Float))
        }
        _ => None,
    }
}

#[derive(Debug, Clone)]
enum Binding {
    Unbound,
    /// What a type variable was unified with. This can be another variable, so finding
    /// what a variable stands for means following bindings until one is not bound.
    Type(Type),
    Const(ConstParameterValue),
}

#[derive(Debug, Clone)]
struct VarInfo {
    kind: VarKind,
    origin: VarOrigin,
    /// Whether this variable, or one that was unified with it, is the type of a diverging
    /// expression. Only meaningful while the variable is unbound.
    diverging: bool,
    binding: Binding,
}

impl VarInfo {
    fn new(kind: VarKind, origin: VarOrigin) -> Self {
        Self {
            kind,
            diverging: origin.is_diverging(),
            origin,
            binding: Binding::Unbound,
        }
    }
}

#[derive(Debug)]
enum Update {
    /// The variable was bound.
    Bind(VarId),
    /// The variable was marked as diverging.
    Diverging(VarId),
}

/// A point the table can be [rolled back](InferTable::rollback_to) to.
#[derive(Debug)]
#[must_use = "a snapshot has to be committed or rolled back"]
pub struct Snapshot {
    vars_len: usize,
    undo_len: usize,
}

/// The inference variables of one body and everything known about them.
#[derive(Debug)]
pub struct InferTable {
    factory: UnknownFactory,
    /// In order of registration, which is what lets a rollback drop the variables created
    /// since the snapshot.
    vars: IndexMap<VarId, VarInfo>,
    /// The variables that stand for associated types: `<T as Iterator>::Item` is the same
    /// type wherever it is written, so it is the same variable too. Left alone while a
    /// snapshot is open, because a variable made then does not outlive a rollback.
    projections: HashMap<UnresolvedAssociatedType, Type>,
    /// What to revert on a rollback. Only recorded while a snapshot is open.
    undo_log: Vec<Update>,
    open_snapshots: usize,
}

impl Default for InferTable {
    fn default() -> Self {
        Self::new()
    }
}

impl InferTable {
    pub fn new() -> Self {
        Self {
            factory: UnknownFactory::new(),
            vars: IndexMap::new(),
            projections: HashMap::new(),
            undo_log: Vec::new(),
            open_snapshots: 0,
        }
    }

    /// A new variable that can turn out to be any type.
    pub fn fresh_type(&mut self, origin: VarOrigin) -> Type {
        let unknown = self.factory.create_unknown_type();
        self.register(unknown.into(), VarKind::General, origin);
        Type::Unknown(unknown)
    }

    /// A new variable for the type of an unsuffixed integer literal.
    pub fn fresh_integer(&mut self, origin: VarOrigin) -> Type {
        let unknown = self.factory.create_unknown_type();
        self.register(unknown.into(), VarKind::Integer, origin);
        Type::Numeric(NumericType::UnknownInteger(unknown))
    }

    /// A new variable for the type of an unsuffixed float literal.
    pub fn fresh_float(&mut self, origin: VarOrigin) -> Type {
        let unknown = self.factory.create_unknown_type();
        self.register(unknown.into(), VarKind::Float, origin);
        Type::Numeric(NumericType::UnknownFloat(unknown))
    }

    /// A new variable for a const value.
    pub fn fresh_const(&mut self, origin: VarOrigin) -> ConstParameterValue {
        let unknown = self.factory.create_unknown_const();
        self.register(unknown.into(), VarKind::Const, origin);
        ConstParameterValue::Unknown(unknown)
    }

    /// The allocator the table takes its variables from, for code that creates variables
    /// while building a type and does not know about the table. The variables it hands
    /// out belong to this table, and [`Self::adopt`] is how the table learns what they
    /// stand for.
    pub fn factory(&mut self) -> &mut UnknownFactory {
        &mut self.factory
    }

    /// Record `origin` for every variable in `type_` that the table has not seen before:
    /// the ones allocated through [`Self::factory`] while `type_` was being built.
    pub fn adopt(&mut self, type_: &Type, origin: &VarOrigin) {
        for inner in type_.all_inner_types() {
            if let Some((var, kind)) = type_variable(inner) {
                self.vars
                    .entry(var)
                    .or_insert_with(|| VarInfo::new(kind, origin.clone()));
            }
        }
        for value in type_.all_inner_const_params() {
            if let ConstParameterValue::Unknown(unknown) = value {
                self.vars
                    .entry((*unknown).into())
                    .or_insert_with(|| VarInfo::new(VarKind::Const, origin.clone()));
            }
        }
    }

    /// `type_` with a new variable for every `_` in it that nobody made a variable for.
    pub fn replace_placeholders(&mut self, type_: &Type, origin: &VarOrigin) -> Type {
        let has_placeholders = type_.all_inner_types().any(|inner| inner == &Type::Infer)
            || type_
                .all_inner_const_params()
                .any(|value| matches!(value, ConstParameterValue::Infer));
        if !has_placeholders {
            return type_.clone();
        }
        ReplacePlaceholders {
            table: self,
            origin,
        }
        .map_type(type_)
    }

    /// `type_` with a new variable in place of every closure type inside it. The type of
    /// a closure itself is left as it is.
    pub fn erase_inner_closures(&mut self, type_: &Type) -> Type {
        if type_.is_closure() || !type_.all_inner_types().any(Type::is_closure) {
            return type_.clone();
        }
        EraseClosures { table: self }.map_type(type_)
    }

    /// The variable that already stands for the associated type `projection`, if one was
    /// [recorded](Self::record_projection).
    pub(super) fn projection_variable(
        &self,
        projection: &UnresolvedAssociatedType,
    ) -> Option<Type> {
        if self.open_snapshots > 0 {
            return None;
        }
        self.projections.get(projection).cloned()
    }

    /// Remember that `variable` stands for the associated type `projection`.
    pub(super) fn record_projection(
        &mut self,
        projection: UnresolvedAssociatedType,
        variable: Type,
    ) {
        if self.open_snapshots == 0 {
            self.projections.insert(projection, variable);
        }
    }

    /// [`Self::adopt`] for a const value.
    pub fn adopt_const(&mut self, value: &ConstParameterValue, origin: &VarOrigin) {
        if let ConstParameterValue::Unknown(unknown) = value {
            self.vars
                .entry((*unknown).into())
                .or_insert_with(|| VarInfo::new(VarKind::Const, origin.clone()));
        }
    }

    /// What every resolved variable stands for, as a mapping that rewrites a type the way
    /// [`Self::resolve`] does. This is how what was inferred is written into a tree that
    /// mentions the variables. Variables nothing is known about are not in it.
    pub fn resolution_mapping(&self) -> ParamMapping {
        let mut mapping = ParamMapping::new();
        for (var, info) in &self.vars {
            match &info.binding {
                Binding::Unbound => {}
                Binding::Type(_) => {
                    let unknown = UnknownType::new(var.0);
                    let key = match info.kind {
                        VarKind::Integer => Type::Numeric(NumericType::UnknownInteger(unknown)),
                        VarKind::Float => Type::Numeric(NumericType::UnknownFloat(unknown)),
                        VarKind::General | VarKind::Const => Type::Unknown(unknown),
                    };
                    let value = self.resolve(&key);
                    mapping.insert_type_mapping(key, value);
                }
                Binding::Const(_) => {
                    let key = ConstParameterValue::Unknown(UnknownConstParamValue::new(var.0));
                    let value = self.shallow_resolve_const(&key);
                    mapping.insert_const_mapping(key, value);
                }
            }
        }
        mapping
    }

    fn register(&mut self, var: VarId, kind: VarKind, origin: VarOrigin) {
        self.vars.insert(var, VarInfo::new(kind, origin));
    }

    /// `None` for a variable the table has not seen.
    pub fn kind(&self, var: VarId) -> Option<VarKind> {
        self.vars.get(&var).map(|info| info.kind)
    }

    /// `None` for a variable the table has not seen.
    pub fn origin(&self, var: VarId) -> Option<&VarOrigin> {
        self.vars.get(&var).map(|info| &info.origin)
    }

    /// The unbound variable that `var` stands for after following what it was unified
    /// with: `var` itself unless it was unified with another variable. When `var` was
    /// resolved to a type that is not a variable, this is the last variable on the way.
    pub fn root(&self, var: VarId) -> VarId {
        let mut current = var;
        loop {
            let Some(VarInfo {
                binding: Binding::Type(bound),
                ..
            }) = self.vars.get(&current)
            else {
                return current;
            };
            let Some((next, _)) = type_variable(bound) else {
                return current;
            };
            current = next;
        }
    }

    /// Whether `var` is unresolved and stands for the type of a diverging expression, or
    /// was unified with a variable that does.
    pub fn is_diverging(&self, var: VarId) -> bool {
        self.vars
            .get(&self.root(var))
            .is_some_and(|info| matches!(info.binding, Binding::Unbound) && info.diverging)
    }

    /// The variables nothing is known about yet, in order of creation.
    pub fn unresolved_vars(&self) -> impl Iterator<Item = (VarId, VarKind, &VarOrigin)> {
        self.vars
            .iter()
            .filter(|(_, info)| matches!(info.binding, Binding::Unbound))
            .map(|(var, info)| (*var, info.kind, &info.origin))
    }

    /// Convert `type_` to its resolved type, or return it unchanged if it's still unresolved.
    /// Only the outermost layer is looked at: the result can still
    /// contain resolved variables. It is a variable only if that variable is unresolved.
    pub fn shallow_resolve(&self, type_: &Type) -> Type {
        let mut current = type_;
        loop {
            let Some((var, _)) = type_variable(current) else {
                return current.clone();
            };
            let Some(VarInfo {
                binding: Binding::Type(bound),
                ..
            }) = self.vars.get(&var)
            else {
                return current.clone();
            };
            current = bound;
        }
    }

    /// Convert `value` to its resolved value, or return it unchanged if it's still unresolved.
    pub fn shallow_resolve_const(&self, value: &ConstParameterValue) -> ConstParameterValue {
        let mut current = value;
        loop {
            let ConstParameterValue::Unknown(unknown) = current else {
                return current.clone();
            };
            let Some(VarInfo {
                binding: Binding::Const(bound),
                ..
            }) = self.vars.get(&VarId::from(*unknown))
            else {
                return current.clone();
            };
            current = bound;
        }
    }

    /// Resolve the unbound type variable `var` to `value`.
    pub(super) fn bind_type(&mut self, var: VarId, kind: VarKind, value: Type) {
        self.bind(var, kind, Binding::Type(value));
    }

    /// Resolve the unbound const variable `var` to `value`.
    pub(super) fn bind_const(&mut self, var: VarId, value: ConstParameterValue) {
        self.bind(var, VarKind::Const, Binding::Const(value));
    }

    fn bind(&mut self, var: VarId, kind: VarKind, binding: Binding) {
        let info = self
            .vars
            .entry(var)
            .or_insert_with(|| VarInfo::new(kind, VarOrigin::Unspecified));
        debug_assert!(matches!(info.binding, Binding::Unbound));
        info.binding = binding;
        if self.open_snapshots > 0 {
            self.undo_log.push(Update::Bind(var));
        }
    }

    /// Resolve the unresolved type variable `var` to `type_`, with nothing to check: the
    /// caller knows that the variable can be that type. This is for the types that
    /// variables fall back to when nothing else decided them.
    pub fn resolve_var(&mut self, var: VarId, type_: &Type) {
        let Some(info) = self.vars.get(&var) else {
            return;
        };
        if !matches!(info.binding, Binding::Unbound) {
            return;
        }
        let kind = info.kind;
        self.bind_type(var, kind, type_.clone());
    }

    /// Make the unbound type variable `from` stand for the unbound type variable `into`,
    /// written as the type `into_type`.
    pub(super) fn union(
        &mut self,
        (from, from_kind): (VarId, VarKind),
        (into, into_kind): (VarId, VarKind),
        into_type: Type,
    ) {
        let from_diverging = self.vars.get(&from).is_some_and(|info| info.diverging);
        self.bind_type(from, from_kind, into_type);
        let into_info = self
            .vars
            .entry(into)
            .or_insert_with(|| VarInfo::new(into_kind, VarOrigin::Unspecified));
        if from_diverging && !into_info.diverging {
            into_info.diverging = true;
            if self.open_snapshots > 0 {
                self.undo_log.push(Update::Diverging(into));
            }
        }
    }

    /// Remember the current state, to return to it with [`Self::rollback_to`] or keep
    /// what follows with [`Self::commit`]. Snapshots nest and have to be closed in the
    /// reverse of the order they were taken in.
    pub fn snapshot(&mut self) -> Snapshot {
        self.open_snapshots += 1;
        Snapshot {
            vars_len: self.vars.len(),
            undo_len: self.undo_log.len(),
        }
    }

    /// Forget everything that happened since `snapshot` was taken: the variables created
    /// since then no longer exist, and the ones resolved since then are unresolved again.
    pub fn rollback_to(&mut self, snapshot: Snapshot) {
        debug_assert!(snapshot.undo_len <= self.undo_log.len());
        for update in self.undo_log.drain(snapshot.undo_len..).rev() {
            match update {
                Update::Bind(var) => {
                    if let Some(info) = self.vars.get_mut(&var) {
                        info.binding = Binding::Unbound;
                    }
                }
                Update::Diverging(var) => {
                    if let Some(info) = self.vars.get_mut(&var) {
                        info.diverging = false;
                    }
                }
            }
        }
        self.vars.truncate(snapshot.vars_len);
        self.close_snapshot();
    }

    /// Keep everything that happened since `snapshot` was taken.
    pub fn commit(&mut self, snapshot: Snapshot) {
        debug_assert!(snapshot.undo_len <= self.undo_log.len());
        self.close_snapshot();
    }

    fn close_snapshot(&mut self) {
        debug_assert!(self.open_snapshots > 0);
        self.open_snapshots -= 1;
        if self.open_snapshots == 0 {
            self.undo_log.clear();
        }
    }

    /// Run `f` and then undo everything it did to the table. This is how a question such
    /// as "could these two types be the same?" is asked without committing to the answer.
    pub fn probe<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let snapshot = self.snapshot();
        let result = f(self);
        self.rollback_to(snapshot);
        result
    }
}

/// Makes a variable of every `_` that is not one.
struct ReplacePlaceholders<'a> {
    table: &'a mut InferTable,
    origin: &'a VarOrigin,
}

impl TypeMap for ReplacePlaceholders<'_> {
    fn map_type(&mut self, type_: &Type) -> Type {
        match type_ {
            Type::Infer => self.table.fresh_type(self.origin.clone()),
            _ => self.map_parts(type_),
        }
    }

    fn map_const(&mut self, value: &ConstParameterValue) -> ConstParameterValue {
        match value {
            ConstParameterValue::Infer => self.table.fresh_const(self.origin.clone()),
            _ => value.clone(),
        }
    }
}

/// Makes a variable of every closure type.
struct EraseClosures<'a> {
    table: &'a mut InferTable,
}

impl TypeMap for EraseClosures<'_> {
    fn map_type(&mut self, type_: &Type) -> Type {
        match type_ {
            Type::Closure(_) => self.table.fresh_type(VarOrigin::Tainted),
            _ => self.map_parts(type_),
        }
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::infer::test_utils::{origin, tuple},
        proc_macro2::Span,
    };

    #[test]
    fn fresh_variables_are_distinct_and_unresolved() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        let b = table.fresh_integer(origin());
        let c = table.fresh_float(origin());
        let d = table.fresh_const(origin());
        assert_ne!(a, b);
        assert_ne!(b, c);
        assert_eq!(table.shallow_resolve(&a), a);
        assert_eq!(table.shallow_resolve_const(&d), d);
        let kinds: Vec<_> = table.unresolved_vars().map(|(_, kind, _)| kind).collect();
        assert_eq!(
            kinds,
            [
                VarKind::General,
                VarKind::Integer,
                VarKind::Float,
                VarKind::Const
            ]
        );
    }

    #[test]
    fn adopt_registers_variables_allocated_through_the_factory() {
        let mut table = InferTable::new();
        let item = Type::Unknown(table.factory().create_unknown_type());
        let length = ConstParameterValue::Unknown(table.factory().create_unknown_const());
        let array: Type = crate::type_::ArrayType::new(item.clone(), length).into();
        assert_eq!(table.unresolved_vars().count(), 0);

        let placeholder = VarOrigin::Placeholder {
            span: Span::call_site(),
        };
        table.adopt(&array, &placeholder);
        let kinds: Vec<_> = table.unresolved_vars().map(|(_, kind, _)| kind).collect();
        assert_eq!(kinds, [VarKind::General, VarKind::Const]);
        let (var, _) = type_variable(&item).unwrap();
        assert!(matches!(
            table.origin(var),
            Some(VarOrigin::Placeholder { .. })
        ));

        // A variable that is already known keeps the origin it has.
        table.adopt(&array, &origin());
        assert!(matches!(
            table.origin(var),
            Some(VarOrigin::Placeholder { .. })
        ));
    }

    #[test]
    fn rollback_undoes_bindings_and_drops_new_variables() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());

        let snapshot = table.snapshot();
        let b = table.fresh_type(origin());
        table.unify(&a, &tuple(vec![b.clone(), Type::U8])).unwrap();
        table.unify(&b, &Type::BOOL).unwrap();
        assert_eq!(table.resolve(&a), tuple(vec![Type::BOOL, Type::U8]));
        table.rollback_to(snapshot);

        assert_eq!(table.resolve(&a), a);
        assert_eq!(table.unresolved_vars().count(), 1);
    }

    #[test]
    fn commit_keeps_bindings() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        let snapshot = table.snapshot();
        table.unify(&a, &Type::U8).unwrap();
        table.commit(snapshot);
        assert_eq!(table.resolve(&a), Type::U8);
    }

    #[test]
    fn nested_snapshots_roll_back_independently() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        let b = table.fresh_type(origin());

        let outer = table.snapshot();
        table.unify(&a, &Type::U8).unwrap();
        let inner = table.snapshot();
        table.unify(&b, &Type::BOOL).unwrap();
        table.rollback_to(inner);
        assert_eq!(table.resolve(&a), Type::U8);
        assert_eq!(table.resolve(&b), b);

        // What an inner snapshot committed is still the outer one's to undo.
        let inner = table.snapshot();
        table.unify(&b, &Type::CHAR).unwrap();
        table.commit(inner);
        assert_eq!(table.resolve(&b), Type::CHAR);
        table.rollback_to(outer);
        assert_eq!(table.resolve(&a), a);
        assert_eq!(table.resolve(&b), b);
    }

    #[test]
    fn probe_leaves_no_trace() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        let unified = table.probe(|table| table.unify(&a, &Type::U8).is_ok());
        assert!(unified);
        assert_eq!(table.resolve(&a), a);
    }

    #[test]
    fn diverging_spreads_to_the_variables_it_is_unified_with() {
        let mut table = InferTable::new();
        let plain = table.fresh_type(origin());
        let diverging = table.fresh_type(VarOrigin::Diverging {
            span: Span::call_site(),
        });
        let (plain_var, _) = type_variable(&plain).unwrap();
        let (diverging_var, _) = type_variable(&diverging).unwrap();
        assert!(!table.is_diverging(plain_var));
        assert!(table.is_diverging(diverging_var));

        let snapshot = table.snapshot();
        table.unify(&plain, &diverging).unwrap();
        assert!(table.is_diverging(plain_var));
        assert!(table.is_diverging(diverging_var));
        assert_eq!(table.root(diverging_var), table.root(plain_var));
        table.rollback_to(snapshot);
        assert!(!table.is_diverging(plain_var));

        // Once it is resolved to a type, there is nothing diverging about it.
        table.unify(&plain, &diverging).unwrap();
        table.unify(&plain, &Type::U8).unwrap();
        assert!(!table.is_diverging(diverging_var));
    }
}
