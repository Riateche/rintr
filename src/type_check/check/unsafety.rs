//! The unsafety check: an operation that is only allowed in an unsafe context is rejected
//! anywhere else.
//!
//! It runs over a body whose types are settled.
//! An unsafe context is the body of an `unsafe fn` or
//! the inside of an `unsafe { .. }` block, and a closure is in the context it is written in.
//! The unsafe operations are:
//!
//! * calling an `unsafe fn`, by name or through a pointer;
//! * dereferencing a raw pointer;
//! * using a `static mut`, other than to take its address with `&raw`;
//! * reading a field of a union, in an expression or by a pattern (writing a union is safe);
//! * building a value of a type with `#[rustc_layout_scalar_valid_range_*]`, and writing
//!   to a field of one or borrowing it in a way that allows a write.
//!
//! Not checked: `#[target_feature]` functions (not yet supported).

use {
    crate::{
        Error, Result,
        definitions::{
            FunctionDefinition, FunctionImplementation, StructVariantOrUnionDefinition,
            TraitItemItemKind,
        },
        error::ErrorId,
        scope_path::{ScopePath, ScopePathComponent},
        type_::Type,
        type_check::{
            BlockOrExpression,
            check::context::Checker,
            expression::{Expression, ExpressionKind, FieldAccessKind},
            pattern::{Pattern, PatternKind},
            resolver::SynFnOrConst,
            visit::{Node, visit_direct_children},
        },
    },
    proc_macro2::Span,
    std::mem,
};

impl Checker<'_> {
    /// Report every unsafe operation of the body that is outside of an unsafe context.
    pub(super) fn check_unsafety(&mut self, tree: &BlockOrExpression) -> Result<()> {
        let in_unsafe_fn = match &self.input.syn_repr {
            SynFnOrConst::Fn(syn_repr) => syn_repr
                .signature()
                .is_some_and(|signature| matches!(signature.safety, syn::Safety::Unsafe(_))),
            SynFnOrConst::Const(_) => false,
        };
        let mut check = UnsafetyCheck {
            in_unsafe_context: in_unsafe_fn,
            in_assignment: false,
            in_union_destructure: false,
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

/// An operation that needs an unsafe context.
enum UnsafeOperation {
    /// The call of an `unsafe fn`, with the name of the function if it is called by name.
    Call(Option<String>),
    DerefOfRawPointer,
    UseOfMutableStatic,
    AccessToUnionField,
    InitializingLayoutConstrainedType,
    MutationOfLayoutConstrainedField,
    BorrowOfLayoutConstrainedField,
}

impl UnsafeOperation {
    /// What the operation is, as `rustc` words it.
    fn description(&self) -> String {
        match self {
            Self::Call(Some(name)) => format!("call to unsafe function `{name}`"),
            Self::Call(None) => "call to unsafe function".into(),
            Self::DerefOfRawPointer => "dereference of raw pointer".into(),
            Self::UseOfMutableStatic => "use of mutable static".into(),
            Self::AccessToUnionField => "access to union field".into(),
            Self::InitializingLayoutConstrainedType => {
                "initializing type with `rustc_layout_scalar_valid_range` attr".into()
            }
            Self::MutationOfLayoutConstrainedField => "mutation of layout constrained field".into(),
            Self::BorrowOfLayoutConstrainedField => {
                "borrow of layout constrained field with interior mutability".into()
            }
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Call(_) => "call to unsafe function".into(),
            Self::DerefOfRawPointer
            | Self::UseOfMutableStatic
            | Self::AccessToUnionField
            | Self::InitializingLayoutConstrainedType
            | Self::MutationOfLayoutConstrainedField
            | Self::BorrowOfLayoutConstrainedField => self.description(),
        }
    }
}

struct UnsafetyCheck {
    /// Whether the node being visited is in an unsafe context.
    in_unsafe_context: bool,
    /// Whether the node being visited is the place an assignment writes to, or a place
    /// that this one is a field of. Writing to a field of a union reads nothing.
    in_assignment: bool,
    /// Whether the pattern being visited matches a field of a union.
    in_union_destructure: bool,
    errors: Vec<Error>,
}

impl UnsafetyCheck {
    fn require_unsafe(&mut self, operation: UnsafeOperation, span: &Span) {
        if self.in_unsafe_context {
            return;
        }
        self.errors.push(Error::new(
            ErrorId::UnsafeOperation,
            span,
            format!(
                "{} is unsafe and requires unsafe block",
                operation.description()
            ),
            operation.label(),
            Checker::ERROR_LEVEL,
        ));
    }

    fn node(&mut self, node: Node<'_>) -> Result<()> {
        match node {
            Node::Expression(expression) => self.expression(expression),
            Node::Pattern(pattern) => self.pattern(pattern),
            Node::Block(_) | Node::Local(_) => self.children(node),
        }
    }

    fn children(&mut self, node: Node<'_>) -> Result<()> {
        visit_direct_children(node, &mut |child| self.node(child))
    }

    fn expression(&mut self, expression: &Expression) -> Result<()> {
        // Only a field of the place that is written to is written to as well. Anything
        // else below it is evaluated: the pointer of a deref, the index of an element.
        let in_assignment = mem::replace(&mut self.in_assignment, false);
        let span = &expression.span;
        match &expression.kind {
            ExpressionKind::Block(block) => {
                if block.is_unsafe {
                    let was_in_unsafe = mem::replace(&mut self.in_unsafe_context, true);
                    let result = self.children(Node::Expression(expression));
                    self.in_unsafe_context = was_in_unsafe;
                    return result;
                }
            }
            ExpressionKind::Call(call) => {
                match &call.callable.kind {
                    ExpressionKind::FunctionPointer(pointer) => {
                        if is_unsafe_function(&pointer.definition) {
                            let name = function_name(&pointer.definition);
                            self.require_unsafe(UnsafeOperation::Call(Some(name)), span);
                        }
                    }
                    _ => {
                        if let Type::Fn(fn_type) = &call.callable.type_
                            && fn_type.is_unsafe()
                        {
                            self.require_unsafe(UnsafeOperation::Call(None), span);
                        }
                    }
                }
                // The constructor of a tuple struct builds the struct.
                if let ExpressionKind::FunctionPointer(pointer) = &call.callable.kind
                    && let FunctionImplementation::StructConstructor(definition) =
                        pointer.definition.implementation()
                    && definition.scalar_valid_range().is_some()
                {
                    self.require_unsafe(UnsafeOperation::InitializingLayoutConstrainedType, span);
                }
            }
            ExpressionKind::StructOrVariant(struct_) => {
                if let StructVariantOrUnionDefinition::Struct(definition) = &struct_.definition
                    && definition.scalar_valid_range().is_some()
                {
                    self.require_unsafe(UnsafeOperation::InitializingLayoutConstrainedType, span);
                }
            }
            ExpressionKind::Unary(unary) => {
                if matches!(unary.op, syn::UnOp::Deref(_)) && unary.base.type_.is_pointer() {
                    self.require_unsafe(UnsafeOperation::DerefOfRawPointer, span);
                }
            }
            ExpressionKind::Static(static_) => {
                if static_.definition.is_mutable() {
                    self.require_unsafe(UnsafeOperation::UseOfMutableStatic, span);
                }
            }
            ExpressionKind::Reference(reference) => {
                if reference.is_raw {
                    // The address of a static is known without touching what it holds.
                    if matches!(reference.base.kind, ExpressionKind::Static(_)) {
                        return Ok(());
                    }
                } else if through_layout_constrained_field(&reference.base) {
                    if reference.is_mutable {
                        self.require_unsafe(
                            UnsafeOperation::MutationOfLayoutConstrainedField,
                            span,
                        );
                    } else if may_have_interior_mutability(&reference.base.type_) {
                        self.require_unsafe(UnsafeOperation::BorrowOfLayoutConstrainedField, span);
                    }
                }
            }
            ExpressionKind::FieldAccess(field) => {
                if matches!(field.kind, Some(FieldAccessKind::Union(_))) && !in_assignment {
                    self.require_unsafe(UnsafeOperation::AccessToUnionField, span);
                }
                self.in_assignment = in_assignment;
                let result = self.expression(&field.base);
                self.in_assignment = false;
                return result;
            }
            ExpressionKind::Parenthesized(inner) => {
                self.in_assignment = in_assignment;
                let result = self.expression(&inner.inner);
                self.in_assignment = false;
                return result;
            }
            ExpressionKind::Group(inner) => {
                self.in_assignment = in_assignment;
                let result = self.expression(&inner.inner);
                self.in_assignment = false;
                return result;
            }
            ExpressionKind::Assign(assign) => {
                if through_layout_constrained_field(&assign.left) {
                    self.require_unsafe(UnsafeOperation::MutationOfLayoutConstrainedField, span);
                }
                self.in_assignment = true;
                let result = self.expression(&assign.left);
                self.in_assignment = false;
                result?;
                return self.expression(&assign.right);
            }
            ExpressionKind::Binary(binary) => {
                // A compound assignment reads the place before it writes to it, so nothing
                // about it is a plain write.
                if is_compound_assignment(&binary.op)
                    && through_layout_constrained_field(&binary.left)
                {
                    self.require_unsafe(UnsafeOperation::MutationOfLayoutConstrainedField, span);
                }
            }
            _ => {}
        }
        self.children(Node::Expression(expression))
    }

    fn pattern(&mut self, pattern: &Pattern) -> Result<()> {
        if self.in_union_destructure {
            match pattern.kind() {
                // These read nothing themselves. What an alternative of an or-pattern
                // reads is decided by the alternative.
                PatternKind::Wild(_)
                | PatternKind::Rest(_)
                | PatternKind::Or(_)
                | PatternKind::Parenthesized(_) => {}
                // A binding takes the value of the field out, and anything else decides
                // whether it matches by looking at it.
                PatternKind::Const(_)
                | PatternKind::StructOrVariant(_)
                | PatternKind::NewBinding(_)
                | PatternKind::Literal(_)
                | PatternKind::Range(_)
                | PatternKind::Reference(_)
                | PatternKind::Slice(_)
                | PatternKind::Tuple(_) => {
                    self.require_unsafe(
                        UnsafeOperation::AccessToUnionField,
                        &pattern.syn_repr.span(),
                    );
                    // The whole pattern is reported, so nothing inside it has to be.
                    return Ok(());
                }
            }
        }
        if let PatternKind::StructOrVariant(struct_) = pattern.kind()
            && struct_.definition.is_union()
        {
            let was_destructure = mem::replace(&mut self.in_union_destructure, true);
            let result = self.children(Node::Pattern(pattern));
            self.in_union_destructure = was_destructure;
            return result;
        }
        self.children(Node::Pattern(pattern))
    }
}

fn is_compound_assignment(op: &syn::BinOp) -> bool {
    matches!(
        op,
        syn::BinOp::AddAssign(_)
            | syn::BinOp::SubAssign(_)
            | syn::BinOp::MulAssign(_)
            | syn::BinOp::DivAssign(_)
            | syn::BinOp::RemAssign(_)
            | syn::BinOp::BitXorAssign(_)
            | syn::BinOp::BitAndAssign(_)
            | syn::BinOp::BitOrAssign(_)
            | syn::BinOp::ShlAssign(_)
            | syn::BinOp::ShrAssign(_)
    )
}

/// Whether the place `expression` is, or is inside of, a field of a struct with
/// `#[rustc_layout_scalar_valid_range_*]`.
///
/// Only the place itself is looked at: a deref leads to another place, which is not
/// constrained by what the pointer to it is stored in.
fn through_layout_constrained_field(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::FieldAccess(field) => {
            if let Some(FieldAccessKind::Struct(definition)) = &field.kind
                && definition.scalar_valid_range().is_some()
            {
                return true;
            }
            through_layout_constrained_field(&field.base)
        }
        ExpressionKind::Parenthesized(inner) => through_layout_constrained_field(&inner.inner),
        ExpressionKind::Group(inner) => through_layout_constrained_field(&inner.inner),
        _ => false,
    }
}

/// Whether a shared reference to a value of `type_` may allow writing to it.
///
/// This is `!Freeze`, decided from the shape of the type alone: nothing here evaluates
/// auto traits. The scalars and pointers that a layout constrained field is made of are
/// recognized, and any other type is taken to possibly hold an `UnsafeCell`.
fn may_have_interior_mutability(type_: &Type) -> bool {
    match type_ {
        Type::Numeric(_)
        | Type::Str
        | Type::Never
        | Type::Fn(_)
        | Type::Ref(_)
        | Type::Pointer(_) => false,
        Type::Array(array) => may_have_interior_mutability(array.item()),
        Type::Slice(slice) => may_have_interior_mutability(slice.item()),
        Type::Tuple(tuple) => tuple.fields().iter().any(may_have_interior_mutability),
        _ => true,
    }
}

/// Whether calling `definition` by name is an unsafe operation.
///
/// A method of a trait is as unsafe as the trait declares it, whatever the `impl` that the
/// call was resolved to says: an `impl` may leave `unsafe` out, and the call still goes
/// through the method of the trait.
fn is_unsafe_function(definition: &FunctionDefinition) -> bool {
    if let Some(trait_instance) = definition.trait_instance()
        && let Ok(item) = trait_instance.trait_().item(definition.ident())
        && let TraitItemItemKind::Method { syn_item, .. } = &item.kind
    {
        return matches!(syn_item.sig.safety, syn::Safety::Unsafe(_));
    }
    definition.fn_type().is_unsafe()
}

/// The name of a function as `rustc` prints it in this diagnostic: `function`,
/// `Type::method` or `Trait::method`, without the module they are in.
fn function_name(definition: &FunctionDefinition) -> String {
    let ident = definition.ident();
    if let Some(trait_instance) = definition.trait_instance() {
        return format!("{}::{ident}", trait_instance.trait_().ident());
    }
    let is_in_impl = definition
        .fn_scope_path()
        .components()
        .iter()
        .any(|component| matches!(component, ScopePathComponent::Impl(_)));
    if is_in_impl && let Some(self_type) = definition.self_type() {
        let self_type = match self_type {
            Type::Struct(type_) => item_name(type_.struct_scope_path()),
            Type::Enum(type_) => item_name(type_.enum_scope_path()),
            Type::Union(type_) => item_name(type_.union_scope_path()),
            _ => None,
        }
        .unwrap_or_else(|| self_type.to_string());
        return format!("{self_type}::{ident}");
    }
    ident.to_string()
}

/// The name of the item at `path`, if it has one.
fn item_name(path: &ScopePath) -> Option<String> {
    match path.last()? {
        ScopePathComponent::Module(ident)
        | ScopePathComponent::Type(ident)
        | ScopePathComponent::Trait(ident)
        | ScopePathComponent::Function(ident) => Some(ident.to_string()),
        ScopePathComponent::Impl(_)
        | ScopePathComponent::Closure(_)
        | ScopePathComponent::MatchArm(_)
        | ScopePathComponent::ForLoop(_)
        | ScopePathComponent::IfThen(_)
        | ScopePathComponent::WhileLoop(_)
        | ScopePathComponent::Block(_) => None,
    }
}
