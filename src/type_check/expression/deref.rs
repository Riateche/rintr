//! Dereferencing through `Deref` and `DerefMut` implementations.
//!
//! One `*` in the source becomes two nodes here: the call to `deref`, and a real
//! reference dereference of the `&Target` it returned. That second one is the only
//! kind anything downstream ever sees -- lowering turns it into a
//! [`Projection::Deref`](crate::execution::Projection), and execution follows an
//! address, exactly as it does for a `&T` the user wrote themselves.

use {
    crate::{
        definitions::{MethodDefinition, TraitInstance},
        error::{Context, ErrorLevel, Result},
        operators::WELL_KNOWN_TRAITS,
        packages::TraitRequest,
        type_::{RefType, Type, UnresolvedAssociatedType},
        type_check::{
            context::AnalysisContext,
            expression::{
                Expression, ExpressionKind,
                call::{CallExpression, SynExprCall},
                unary::{SynExprUnary, UnaryExpression},
            },
        },
    },
    proc_macro2::Span,
    syn::Ident,
};

/// How far a value may be dereferenced while looking for something on it.
///
/// It guards against a cyclic `impl Deref for A { type Target = A; }`.
pub const MAX_AUTODEREF_STEPS: usize = 16;

/// How one `*` step is performed.
#[derive(Debug, Clone, PartialEq)]
pub enum DerefKind {
    /// `&T`, `&mut T` or `*const T`: the machine dereference, no trait involved.
    Builtin,
    /// A `Deref`/`DerefMut` impl, or a `T: Deref` bound in a generic body.
    Trait {
        method: MethodDefinition,
        mutable: bool,
    },
}

/// One dereference step: how to take it, and what it yields.
#[derive(Debug, Clone, PartialEq)]
pub struct DerefStep {
    pub kind: DerefKind,
    /// Type of `*expr` after this step.
    pub target: Type,
}

/// The answer to "how is this type dereferenced?".
///
/// Only [`Self::Step`] is actionable; the rest are reasons there is nothing to do, kept
/// apart because callers react to them differently. A missing impl is an error where the
/// user wrote `*`, but merely the end of the chain when method resolution is walking it.
#[derive(Debug, Clone, PartialEq)]
pub enum TypeDerefInfo {
    /// The type still has inference variables; ask again on a later iteration.
    Unknown,
    /// No `Deref` impl. Whether that is an error is the caller's decision.
    NoDeref,
    /// `Deref` is implemented but `DerefMut` is not, and a mutable step was asked for.
    NoDerefMut,
    Step(DerefStep),
}

/// `Deref` or `DerefMut` with no arguments -- neither takes any besides `Self`.
fn deref_trait(context: &AnalysisContext<'_>, mutable: bool) -> Result<TraitInstance> {
    let path = if mutable {
        &WELL_KNOWN_TRAITS.deref_mut
    } else {
        &WELL_KNOWN_TRAITS.deref
    };
    Ok(TraitInstance::new(
        context.interpreter.scopes.trait_item(path)?.clone(),
        Vec::new(),
    ))
}

fn method_ident(mutable: bool, span: &Span) -> Ident {
    Ident::new(if mutable { "deref_mut" } else { "deref" }, span.clone())
}

/// One dereference step for `type_`. `mutable` selects `DerefMut` over `Deref`.
pub fn deref_lookup(
    context: &mut AnalysisContext<'_>,
    type_: &Type,
    mutable: bool,
    span: &Span,
) -> Result<TypeDerefInfo> {
    // Built-in references never consult an impl. `core` does contain
    // `impl<T: ?Sized> Deref for &T`, but its body (`fn deref(&self) -> &T { self }`) is
    // only well-typed under deref coercion, so dispatching there would not terminate.
    // Mutability is not checked here because nothing in the interpreter checks it yet:
    // `*r = v` through a `&T` is already accepted.
    let builtin_target = match type_ {
        Type::Ref(type_) => Some(type_.target().clone()),
        Type::Pointer(type_) => Some(type_.target().clone()),
        _ => None,
    };
    if let Some(target) = builtin_target {
        return Ok(TypeDerefInfo::Step(DerefStep {
            kind: DerefKind::Builtin,
            target,
        }));
    }

    // Binding the call to whatever impl happens to match a half-inferred type would
    // commit to it; wait for the type instead.
    if type_.has_inference_variables() {
        return Ok(TypeDerefInfo::Unknown);
    }

    let error_level = context.error_level;
    let deref = deref_trait(context, false)?;
    let wanted = if mutable {
        deref_trait(context, true)?
    } else {
        deref.clone()
    };

    // A `T: Deref` bound proves the impl exists without there being one to look at: the
    // method comes from the trait declaration, and `Target` stays associated until the
    // body is instantiated.
    let bounds = context
        .interpreter
        .bounds(&context.scope_path, error_level)?
        .trait_impls(type_);
    if bounds.contains(&deref) {
        if !bounds.contains(&wanted) {
            return Ok(TypeDerefInfo::NoDerefMut);
        }
        let method = wanted
            .definition(context.interpreter, error_level)?
            .item(&method_ident(mutable, span))?
            .as_method()
            .context(error_level, "trait item is not a method")?
            .clone();
        return Ok(TypeDerefInfo::Step(DerefStep {
            kind: DerefKind::Trait { method, mutable },
            target: UnresolvedAssociatedType::new(
                type_.clone(),
                deref,
                Ident::new("Target", span.clone()),
            )
            .into(),
        }));
    }

    // Not being derefable is an ordinary outcome here, not a failure worth a message.
    let Ok(deref_impl) =
        context
            .interpreter
            .trait_impl(type_, TraitRequest::Instance(&deref), ErrorLevel::Minimal)
    else {
        return Ok(TypeDerefInfo::NoDeref);
    };
    // `Target` is declared on `Deref`, so it is read from the `Deref` impl even when the
    // step itself goes through `DerefMut`.
    let target = deref_impl
        .item(&Ident::new("Target", span.clone()))?
        .as_type()
        .context(error_level, "`Deref::Target` is not an associated type")?
        .type_()
        .context(error_level, "missing `Target` type in `Deref` impl")?
        .clone();

    let wanted_impl = if mutable {
        let Ok(impl_) = context.interpreter.trait_impl(
            type_,
            TraitRequest::Instance(&wanted),
            ErrorLevel::Minimal,
        ) else {
            return Ok(TypeDerefInfo::NoDerefMut);
        };
        impl_
    } else {
        deref_impl
    };
    // Missing method here is an internal error because we validate the impl before
    // adding it to `package.trait_impls`.
    let method = wanted_impl.method(&method_ident(mutable, span))?.clone();

    Ok(TypeDerefInfo::Step(DerefStep {
        kind: DerefKind::Trait { method, mutable },
        target,
    }))
}

/// Construct an expression representing a dereferencing step.
///
/// For a built-in reference it returns `*base`. For a trait step it is
/// `*Deref::deref(&base)`: the call, and then a dereference of what
/// it returned.
pub fn deref_step_to_expression(
    context: &mut AnalysisContext<'_>,
    base: Expression,
    step: &DerefStep,
    is_mutable_place: bool,
    syn_repr: SynExprUnary,
) -> Result<Expression> {
    let base = match &step.kind {
        DerefKind::Builtin => base,
        DerefKind::Trait { method, mutable } => {
            let call = CallExpression::from_method(
                method,
                vec![Expression::new_reference(base, *mutable)],
                syn_repr.clone(),
                context,
            )?;
            Expression {
                // Taken from the step rather than from the method's return type: under a
                // `T: Deref` bound the declaration returns `&Self::Target`, and `Self` is
                // not this type until the body is instantiated.
                type_: RefType::new(step.target.clone(), *mutable).into(),
                syn_repr: SynExprCall::Unary(syn_repr.clone()).into(),
                kind: call.into(),
            }
        }
    };
    Ok(Expression {
        type_: step.target.clone(),
        syn_repr: base.syn_repr.clone(),
        kind: ExpressionKind::Unary(UnaryExpression {
            base: Box::new(base),
            is_mutable_place,
            syn_repr,
        }),
    })
}

pub fn deref_steps_to_expression(
    context: &mut AnalysisContext<'_>,
    mut base: Expression,
    steps: &[DerefStep],
    is_mutable_place: bool,
    syn_repr: SynExprUnary,
) -> Result<Expression> {
    for step in steps {
        base = deref_step_to_expression(
            context,
            base.clone(),
            step,
            is_mutable_place,
            syn_repr.clone(),
        )?;
    }
    Ok(base)
}
