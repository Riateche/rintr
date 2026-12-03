//! The mutability check: a place is only written to, or borrowed as mutable, if it is
//! mutable.
//!
//! It runs over a body whose types are settled and whose operators are bound, so every
//! mutable use is one of a few nodes: an assignment, a `&mut` or `&raw mut` borrow --
//! written out, or put in for a `&mut self` receiver, an overloaded operator or an index --
//! the call of a closure that mutates what it captured, and a `ref mut` binding. The place
//! that is used is followed to where it starts:
//!
//! * a field or an element is as mutable as what it is a part of;
//! * content of a `Box` is as mutable as the `Box`;
//! * what a `&mut` reference or a `*mut` pointer leads to is mutable, and what a `&`
//!   reference or a `*const` pointer leads to is not;
//! * a binding is mutable if it is declared `mut`, and a static if it is a `static mut`;
//! * a temporary is mutable.
//!
//! Closure captures follow the same rules.
//!
//! Not checked: a binding that is declared without a value can be assigned any number of
//! times. Telling its initialization from an assignment that replaces a value takes
//! knowing which statements were executed before, and nothing here tracks that.

use {
    crate::{
        Error, Result,
        error::ErrorId,
        packages::Definitions,
        type_::Type,
        type_check::{
            BlockOrExpression, LocalId,
            check::context::Checker,
            closure::{ClosureKind, closure_kind},
            expression::{CallExpression, Expression, ExpressionKind, Subcondition},
            local::{Local, LocalInitValue},
            pattern::{Pattern, PatternKind},
            resolver::SynFnOrConst,
            visit::{Node, visit_direct_children},
        },
        well_known::WELL_KNOWN,
    },
    proc_macro2::Span,
    std::collections::{HashMap, HashSet},
    syn::Ident,
};

impl Checker<'_> {
    /// Report every write to a place that is not mutable, and every mutable borrow of one.
    pub(super) fn check_mutability(&mut self, tree: &BlockOrExpression) -> Result<()> {
        let has_mutable_self = match &self.input.syn_repr {
            SynFnOrConst::Fn(syn_repr) => syn_repr
                .signature()
                .and_then(|signature| signature.receiver())
                // The `mut` of `&mut self` is a part of the kind of the receiver.
                .is_some_and(|receiver| receiver.mutability.is_some()),
            SynFnOrConst::Const(_) => false,
        };
        let mut check = MutabilityCheck {
            definitions: self.definitions,
            has_mutable_self,
            declarations: HashMap::new(),
            closure_depth: 0,
            checked_borrows: HashSet::new(),
            errors: Vec::new(),
        };
        check.node(tree.node())?;
        let errors = check.errors;
        for error in errors {
            self.report(error);
        }
        Ok(())
    }
}

/// What is known about a binding from where it is declared.
struct Declaration {
    ident: Ident,
    is_mutable: bool,
    /// Whether the binding has a value from where it is declared on. Only a `let` with no
    /// initializer leaves it without a value.
    has_value: bool,
    is_argument: bool,
    /// How many closures the declaration is nested in.
    closure_depth: usize,
}

/// How a place is used.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MutableUse {
    Assign,
    Borrow,
}

/// Why a place is not mutable.
enum Immutable<'a> {
    /// It is, or is a part of, a binding that is not declared `mut`.
    Binding(&'a LocalId),
    /// It is, or is a part of, a static that is not a `static mut`.
    Static(&'a Ident),
    /// It is reached through the reference or pointer `pointer`, which is `&` or `*const`.
    BehindPointer(&'a Expression),
}

struct MutabilityCheck<'a> {
    definitions: Definitions<'a>,
    /// Whether the receiver of the function is `mut self`.
    has_mutable_self: bool,
    declarations: HashMap<LocalId, Declaration>,
    /// How many closures the node being visited is nested in.
    closure_depth: usize,
    /// The mutable borrows that were checked as a part of the node around them, and are
    /// not checked again on their own.
    checked_borrows: HashSet<*const Expression>,
    errors: Vec<Error>,
}

impl MutabilityCheck<'_> {
    fn node(&mut self, node: Node<'_>) -> Result<()> {
        match node {
            Node::Local(local) => self.local(local)?,
            Node::Expression(expression) => {
                if let ExpressionKind::Closure(_) = &expression.kind {
                    self.closure_depth += 1;
                    let result = self.children(node);
                    self.closure_depth -= 1;
                    return result;
                }
                self.expression(expression)?;
            }
            Node::Pattern(pattern) => {
                if let PatternKind::NewBinding(binding) = pattern.kind() {
                    self.declare(
                        binding.local_id(),
                        binding.is_declared_mutable(),
                        true,
                        false,
                    );
                }
            }
            Node::Block(_) => {}
        }
        self.children(node)
    }

    fn children(&mut self, node: Node<'_>) -> Result<()> {
        visit_direct_children(node, &mut |child| self.node(child))
    }

    /// Record the declaration of a binding, unless the `let` it is in already did.
    fn declare(
        &mut self,
        local_id: &LocalId,
        is_mutable: bool,
        has_value: bool,
        is_argument: bool,
    ) {
        if self.declarations.contains_key(local_id) {
            return;
        }
        let ident = local_id.ident().clone();
        // The receiver is not written as a pattern, so its `mut` is in the signature.
        let is_mutable = is_mutable || (is_argument && ident == "self" && self.has_mutable_self);
        self.declarations.insert(
            local_id.clone(),
            Declaration {
                ident,
                is_mutable,
                has_value,
                is_argument,
                closure_depth: self.closure_depth,
            },
        );
    }

    fn local(&mut self, local: &Local) -> Result<()> {
        let has_value = local.init_value.is_some();
        let is_argument = matches!(local.init_value, Some(LocalInitValue::Argument(_)));
        local.pattern.for_each_pattern(&mut |pattern| {
            if let PatternKind::NewBinding(binding) = pattern.kind() {
                self.declare(
                    binding.local_id(),
                    binding.is_declared_mutable(),
                    has_value,
                    is_argument,
                );
            }
        });
        if let Some(LocalInitValue::Expression(value)) = &local.init_value {
            self.matched(value, &local.pattern);
        }
        Ok(())
    }

    fn expression(&mut self, expression: &Expression) -> Result<()> {
        let span = &expression.span;
        match &expression.kind {
            ExpressionKind::Assign(assign) => {
                self.require_mutable(&assign.left, MutableUse::Assign, span);
            }
            ExpressionKind::Reference(reference) => {
                let expression: *const Expression = expression;
                if reference.is_mutable && !self.checked_borrows.contains(&expression) {
                    self.require_mutable(&reference.base, MutableUse::Borrow, span);
                }
            }
            ExpressionKind::Call(call) => {
                if let Some(place) = built_in_compound_assignment(call) {
                    // The place is written to like an assignment writes to it, and the
                    // borrow that passes it to the operator says nothing more.
                    self.checked_borrows.insert(&call.arguments[0]);
                    self.require_mutable(place, MutableUse::Assign, span);
                } else if closure_kind(self.definitions, &call.callable.type_)?
                    == Some(ClosureKind::FnMut)
                {
                    self.require_mutable(&call.callable, MutableUse::Borrow, &call.callable.span);
                }
            }
            ExpressionKind::Match(match_) => {
                for arm in &match_.arms {
                    self.matched(&match_.base, &arm.pattern);
                }
            }
            ExpressionKind::If(if_) => {
                for item in &if_.condition.items {
                    self.matched_by_condition(item);
                }
            }
            ExpressionKind::WhileLoop(while_) => {
                for item in &while_.condition.items {
                    self.matched_by_condition(item);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn matched_by_condition(&mut self, item: &Subcondition) {
        match item {
            Subcondition::Let { scrutinee, pattern } => self.matched(scrutinee, pattern),
            Subcondition::Bool(_) => {}
        }
    }

    /// `value` is matched against `pattern`: a `ref mut` binding in the pattern borrows the
    /// part of the value that it matches.
    fn matched(&mut self, value: &Expression, pattern: &Pattern) {
        if let Some((span, part)) = mutable_borrow_of_matched_value(pattern, false) {
            self.require_mutable_part(value, &part, MutableUse::Borrow, &span);
        }
    }

    /// Report the use of `place` at `span` if the place is not mutable.
    fn require_mutable(&mut self, place: &Expression, use_: MutableUse, span: &Span) {
        self.require_mutable_part(place, "", use_, span);
    }

    /// Report the use at `span` of the part `part` of `place` if the place is not mutable.
    /// The part is what leads to it from the place: `.0`, `.field`, or nothing for all of it.
    fn require_mutable_part(
        &mut self,
        place: &Expression,
        part: &str,
        use_: MutableUse,
        span: &Span,
    ) {
        let Some(reason) = self.why_immutable(place) else {
            return;
        };
        let description = describe_place(place).map(|place| format!("{place}{part}"));
        let is_whole_place = part.is_empty();
        let (message, label) = match reason {
            Immutable::Binding(local_id) => {
                let declaration = &self.declarations[local_id];
                let name = &declaration.ident;
                let is_whole = is_whole_place
                    && matches!(peel(place).kind, ExpressionKind::LocalBindingValue(_));
                let is_captured = declaration.closure_depth < self.closure_depth;
                match use_ {
                    MutableUse::Assign => {
                        if !is_whole {
                            let place = description.unwrap_or_else(|| name.to_string());
                            (
                                format!(
                                    "cannot assign to `{place}`, as `{name}` is not declared as mutable"
                                ),
                                "cannot assign",
                            )
                        } else if is_captured {
                            (
                                format!(
                                    "cannot assign to `{name}`, as it is not declared as mutable"
                                ),
                                "cannot assign",
                            )
                        } else if !declaration.has_value {
                            // It may be the assignment that gives the binding its value.
                            return;
                        } else if declaration.is_argument {
                            (
                                format!("cannot assign to immutable argument `{name}`"),
                                "cannot assign to immutable argument",
                            )
                        } else {
                            (
                                format!("cannot assign twice to immutable variable `{name}`"),
                                "cannot assign twice to immutable variable",
                            )
                        }
                    }
                    MutableUse::Borrow => {
                        if is_whole {
                            (
                                format!(
                                    "cannot borrow `{name}` as mutable, as it is not declared as mutable"
                                ),
                                "cannot borrow as mutable",
                            )
                        } else {
                            let place = description.unwrap_or_else(|| name.to_string());
                            (
                                format!(
                                    "cannot borrow `{place}` as mutable, as `{name}` is not declared as mutable"
                                ),
                                "cannot borrow as mutable",
                            )
                        }
                    }
                }
            }
            Immutable::Static(name) => {
                let is_whole =
                    is_whole_place && matches!(peel(place).kind, ExpressionKind::Static(_));
                let place = description.unwrap_or_else(|| name.to_string());
                match (use_, is_whole) {
                    (MutableUse::Assign, true) => (
                        format!("cannot assign to immutable static item `{name}`"),
                        "cannot assign",
                    ),
                    (MutableUse::Assign, false) => (
                        format!(
                            "cannot assign to `{place}`, as `{name}` is an immutable static item"
                        ),
                        "cannot assign",
                    ),
                    (MutableUse::Borrow, true) => (
                        format!("cannot borrow immutable static item `{name}` as mutable"),
                        "cannot borrow as mutable",
                    ),
                    (MutableUse::Borrow, false) => (
                        format!(
                            "cannot borrow `{place}` as mutable, as `{name}` is an immutable static item"
                        ),
                        "cannot borrow as mutable",
                    ),
                }
            }
            Immutable::BehindPointer(pointer) => {
                let pointer_kind = match &pointer.type_ {
                    Type::Pointer(_) => "`*const` pointer",
                    _ => "`&` reference",
                };
                match (use_, description) {
                    (MutableUse::Assign, Some(place)) => (
                        format!("cannot assign to `{place}`, which is behind a {pointer_kind}"),
                        "cannot assign",
                    ),
                    (MutableUse::Assign, None) => (
                        format!("cannot assign to data in a {pointer_kind}"),
                        "cannot assign",
                    ),
                    (MutableUse::Borrow, Some(place)) => (
                        format!(
                            "cannot borrow `{place}` as mutable, as it is behind a {pointer_kind}"
                        ),
                        "cannot borrow as mutable",
                    ),
                    (MutableUse::Borrow, None) => (
                        format!("cannot borrow data in a {pointer_kind} as mutable"),
                        "cannot borrow as mutable",
                    ),
                }
            }
        };
        self.errors.push(Error::new(
            ErrorId::NotMutable,
            span,
            message,
            label,
            Checker::ERROR_LEVEL,
        ));
    }

    /// Follow `place` to where it starts, and say what keeps it from being mutable, if
    /// anything does.
    fn why_immutable<'e>(&mut self, place: &'e Expression) -> Option<Immutable<'e>> {
        match &place.kind {
            ExpressionKind::LocalBindingValue(local) => {
                // A binding with no declaration in the body is not one that was written.
                let declaration = self.declarations.get(&local.local_id)?;
                if declaration.is_mutable {
                    return None;
                }
                Some(Immutable::Binding(&local.local_id))
            }
            ExpressionKind::Static(static_) => {
                if static_.definition.is_mutable() {
                    return None;
                }
                Some(Immutable::Static(static_.definition.ident()))
            }
            ExpressionKind::FieldAccess(field) => self.why_immutable(&field.base),
            ExpressionKind::Parenthesized(inner) => self.why_immutable(&inner.inner),
            ExpressionKind::Group(inner) => self.why_immutable(&inner.inner),
            ExpressionKind::Unsize(unsize) => self.why_immutable(&unsize.base),
            ExpressionKind::Unary(unary) => {
                if !matches!(unary.op, syn::UnOp::Deref(_)) {
                    return None;
                }
                if let Some(indexed) = built_in_index_base(&unary.base) {
                    // The borrow that passes the array to the operator is this use of it.
                    self.checked_borrows.insert(indexed.borrow);
                    return self.why_immutable(indexed.base);
                }
                match &unary.base.type_ {
                    Type::Ref(reference) => {
                        if reference.is_mutable() {
                            return None;
                        }
                        Some(Immutable::BehindPointer(&unary.base))
                    }
                    Type::Pointer(pointer) => {
                        if pointer.is_mutable() {
                            return None;
                        }
                        Some(Immutable::BehindPointer(&unary.base))
                    }
                    type_ => {
                        // A `Box` owns what it points to.
                        if type_.box_target().is_some() {
                            return self.why_immutable(&unary.base);
                        }
                        None
                    }
                }
            }
            // A value that is not held by anything can be mutated.
            _ => None,
        }
    }
}

/// `expression` without the parentheses around it.
fn peel(expression: &Expression) -> &Expression {
    match &expression.kind {
        ExpressionKind::Parenthesized(inner) => peel(&inner.inner),
        ExpressionKind::Group(inner) => peel(&inner.inner),
        _ => expression,
    }
}

/// The `ref mut` binding of `pattern` that borrows a part of the value the pattern is
/// matched against, if it has one: its span, and what leads to that part from the value
/// (`.0`, `.field`, nothing for all of it). `behind_reference` is whether a reference was
/// followed on the way to `pattern`: what a binding borrows then is not a part of the
/// matched value.
fn mutable_borrow_of_matched_value(
    pattern: &Pattern,
    behind_reference: bool,
) -> Option<(Span, String)> {
    let behind_reference = behind_reference || pattern.peels_any_reference();
    let inside = |child: &Pattern, part: String| {
        mutable_borrow_of_matched_value(child, behind_reference)
            .map(|(span, rest)| (span, format!("{part}{rest}")))
    };
    match pattern.kind() {
        PatternKind::NewBinding(binding) => {
            if binding.by_ref_mutability() == Some(true) && !behind_reference {
                return Some((pattern.syn_repr.span().into_owned(), String::new()));
            }
            inside(binding.subpattern()?, String::new())
        }
        PatternKind::StructOrVariant(struct_) => struct_.fields.fields().iter().find_map(|field| {
            let definition = &field.field_definition;
            let part = match definition.ident() {
                Some(ident) => format!(".{ident}"),
                None => format!(".{}", definition.index()),
            };
            inside(&field.pattern, part)
        }),
        PatternKind::Tuple(tuple) => tuple
            .fields
            .iter()
            .enumerate()
            .find_map(|(index, field)| inside(field, format!(".{index}"))),
        PatternKind::Slice(slice) => slice
            .elements
            .iter()
            .find_map(|element| inside(element, "[_]".into())),
        PatternKind::Or(or) => or.cases.iter().find_map(|case| inside(case, String::new())),
        PatternKind::Parenthesized(inner) => inside(&inner.inner, String::new()),
        // What is behind a reference is not a part of the value.
        PatternKind::Reference(_)
        | PatternKind::Const(_)
        | PatternKind::Literal(_)
        | PatternKind::Range(_)
        | PatternKind::Rest(_)
        | PatternKind::Wild(_) => None,
    }
}

/// The place that `call` assigns to, if it is a compound assignment between two values of
/// one primitive type: `a += b` with integers is an assignment to `a`, where the same
/// with an overloaded operator is a call that borrows `a`.
fn built_in_compound_assignment(call: &CallExpression) -> Option<&Expression> {
    let ExpressionKind::FunctionPointer(pointer) = &call.callable.kind else {
        return None;
    };
    let trait_path = pointer.definition.trait_instance()?.trait_().trait_path();
    let traits = &WELL_KNOWN.traits;
    let assign_traits = [
        &traits.add_assign,
        &traits.sub_assign,
        &traits.mul_assign,
        &traits.div_assign,
        &traits.rem_assign,
        &traits.bit_and_assign,
        &traits.bit_or_assign,
        &traits.bit_xor_assign,
        &traits.shl_assign,
        &traits.shr_assign,
    ];
    if !assign_traits.contains(&trait_path) {
        return None;
    }
    let [left, right] = call.arguments.as_slice() else {
        return None;
    };
    let ExpressionKind::Reference(reference) = &left.kind else {
        return None;
    };
    let is_primitive = |type_: &Type| matches!(type_, Type::Numeric(_)) || *type_ == Type::BOOL;
    if !is_primitive(&reference.base.type_) || !is_primitive(&right.type_) {
        return None;
    }
    Some(&reference.base)
}

/// An array or a slice that is indexed by a number.
struct BuiltInIndex<'a> {
    base: &'a Expression,
    /// The borrow that passes `base` to the index operator.
    borrow: *const Expression,
}

/// What `expression` indexes, if it is the call that `a[i]` stands for with `a` an array or
/// a slice and `i` a `usize`. The element is a part of `a` then, as a field would be,
/// where anything else that is indexed is borrowed for a call.
fn built_in_index_base(expression: &Expression) -> Option<BuiltInIndex<'_>> {
    let ExpressionKind::Call(call) = &expression.kind else {
        return None;
    };
    let ExpressionKind::FunctionPointer(pointer) = &call.callable.kind else {
        return None;
    };
    let trait_path = pointer.definition.trait_instance()?.trait_().trait_path();
    if trait_path != &WELL_KNOWN.traits.index_mut && trait_path != &WELL_KNOWN.traits.index {
        return None;
    }
    let [borrow, index] = call.arguments.as_slice() else {
        return None;
    };
    let ExpressionKind::Reference(reference) = &borrow.kind else {
        return None;
    };
    if !matches!(reference.base.type_, Type::Array(_) | Type::Slice(_))
        || index.type_ != Type::USIZE
    {
        return None;
    }
    Some(BuiltInIndex {
        base: &reference.base,
        borrow,
    })
}

/// The place `expression` as `rustc` names it in a diagnostic: `x`, `x.f`, `*r`, `a[_]`.
/// A field of what a reference leads to is named without the dereference, the way it is
/// written. `None` for a place that has no name, such as a part of a temporary.
fn describe_place(expression: &Expression) -> Option<String> {
    match &expression.kind {
        ExpressionKind::LocalBindingValue(local) => Some(local.local_id.ident().to_string()),
        ExpressionKind::Static(static_) => Some(static_.definition.ident().to_string()),
        ExpressionKind::Parenthesized(inner) => describe_place(&inner.inner),
        ExpressionKind::Group(inner) => describe_place(&inner.inner),
        ExpressionKind::Unsize(unsize) => describe_place(&unsize.base),
        ExpressionKind::FieldAccess(field) => {
            let base = describe_place(through_deref(&field.base))?;
            let member = match &field.member {
                syn::Member::Named(ident) => ident.to_string(),
                syn::Member::Unnamed(index) => index.index.to_string(),
            };
            Some(format!("{base}.{member}"))
        }
        ExpressionKind::Unary(unary) => {
            if !matches!(unary.op, syn::UnOp::Deref(_)) {
                return None;
            }
            if let Some(indexed) = built_in_index_base(&unary.base) {
                let base = describe_place(through_deref(indexed.base))?;
                return Some(format!("{base}[_]"));
            }
            let base = describe_place(&unary.base)?;
            Some(format!("*{base}"))
        }
        _ => None,
    }
}

/// What `expression` dereferences, if it is a dereference, and `expression` otherwise.
fn through_deref(expression: &Expression) -> &Expression {
    let expression = peel(expression);
    if let ExpressionKind::Unary(unary) = &expression.kind
        && matches!(unary.op, syn::UnOp::Deref(_))
        && built_in_index_base(&unary.base).is_none()
    {
        return &unary.base;
    }
    expression
}
