//! Which borrows are of a constant, and so of memory that is never freed.
//!
//! `rustc` promotes the operand of `&` to a static when it is a constant expression whose
//! value needs no drop and has no interior mutability: `&5`, `&[1, 2]`, `&None`. The
//! reference is then good for `'static`, wherever it is written. Lowering does the same by
//! making the operand a const of its own: see
//! [`LoweringContext::hoist`](super::lower::LoweringContext::hoist).
//!
//! The rules are those of `rustc`'s `promote_consts`, read off the analysed tree. Two things
//! it promotes are not: a call of a `#[rustc_promotable]` function, and an index into a
//! constant array.

use {
    crate::{
        Result,
        borrow_check::{Qualifs, TypeQualifs},
        definitions::{FunctionDefinition, FunctionImplementation, StructVariantOrUnionDefinition},
        type_::Type,
        type_check::expression::{
            CallExpression, CastAction, Expression, ExpressionKind, FieldAccessKind, NumberSource,
            ReferenceExpression,
        },
        well_known::WELL_KNOWN,
    },
    syn::UnOp,
};

/// Whether `reference` borrows a constant that `rustc` would promote.
pub fn is_promotable_borrow(
    reference: &ReferenceExpression,
    types: &TypeQualifs<'_>,
) -> Result<bool> {
    // A borrow of what another reference points at borrows nothing new: whatever that
    // reference borrows is promoted where it is written.
    if matches!(
        strip(&reference.base).kind,
        ExpressionKind::Unary(_) | ExpressionKind::Unsize(_)
    ) {
        return Ok(false);
    }
    Ok(borrow_qualifs(reference, types)?.is_some())
}

/// `Some` if `reference` is a borrow that can be promoted, as a value: a reference, which
/// is free of everything [`Qualifs`] is about.
fn borrow_qualifs(
    reference: &ReferenceExpression,
    types: &TypeQualifs<'_>,
) -> Result<Option<Qualifs>> {
    if reference.is_raw {
        return Ok(None);
    }
    // Nothing can be written through a `&mut` to no elements, which is the one such borrow
    // that is promoted.
    if reference.is_mutable {
        let is_empty_array = match &reference.base.type_ {
            Type::Array(array) => array.length_value() == Some(0),
            _ => false,
        };
        if !is_empty_array {
            return Ok(None);
        }
    }
    let Some(qualifs) = qualifs(&reference.base, types)? else {
        return Ok(None);
    };
    Ok(qualifs.is_none().then_some(Qualifs::NONE))
}

/// What the value of `expression` is, if `expression` is a constant expression: `None` if
/// it is not one.
///
/// The value of a tuple, an array, a struct or a variant is what the values written in it
/// are, rather than what its type allows: `None::<String>` needs no drop.
fn qualifs(expression: &Expression, types: &TypeQualifs<'_>) -> Result<Option<Qualifs>> {
    let all = |operands: &mut dyn Iterator<Item = &Expression>| -> Result<Option<Qualifs>> {
        let mut output = Qualifs::NONE;
        for operand in operands {
            let Some(qualifs) = qualifs(operand, types)? else {
                return Ok(None);
            };
            output = output.or(qualifs);
        }
        Ok(Some(output))
    };
    let of_type = || -> Result<Option<Qualifs>> { Ok(Some(types.of_type(&expression.type_)?)) };
    // An aggregate is what its operands are, and what its type declares on top of them.
    let aggregate = |operands: &mut dyn Iterator<Item = &Expression>| -> Result<Option<Qualifs>> {
        let Some(qualifs) = all(operands)? else {
            return Ok(None);
        };
        Ok(Some(qualifs.or(types.of_declaration(&expression.type_)?)))
    };
    match &expression.kind {
        ExpressionKind::Group(group) => qualifs(&group.inner, types),
        ExpressionKind::Parenthesized(parenthesized) => qualifs(&parenthesized.inner, types),
        ExpressionKind::Literal(_)
        | ExpressionKind::ConstParameter(_)
        | ExpressionKind::FunctionPointer(_) => Ok(Some(Qualifs::NONE)),
        // The value of a const is not looked into: its type has to do.
        ExpressionKind::Const(_) => of_type(),
        ExpressionKind::UnitStructOrVariantValue(_) => aggregate(&mut [].into_iter()),
        ExpressionKind::Tuple(tuple) => all(&mut tuple.fields.iter()),
        ExpressionKind::Array(array) => all(&mut array.elements.iter()),
        ExpressionKind::Repeat(repeat) => qualifs(&repeat.value, types),
        ExpressionKind::StructOrVariant(literal) => {
            if matches!(literal.definition, StructVariantOrUnionDefinition::Union(_)) {
                return Ok(None);
            }
            let fields = literal.fields.iter().map(|field| &*field.value);
            aggregate(&mut fields.chain(literal.rest.as_deref()))
        }
        ExpressionKind::Range(range) => {
            aggregate(&mut range.start.iter().chain(&range.end).map(|bound| &**bound))
        }
        ExpressionKind::Call(call) => {
            let ExpressionKind::FunctionPointer(callable) = &call.callable.kind else {
                return Ok(None);
            };
            match callable.definition.implementation() {
                FunctionImplementation::VariantConstructor(_)
                | FunctionImplementation::StructConstructor(_) => {
                    aggregate(&mut call.arguments.iter())
                }
                _ => {
                    if is_promotable_operator(&callable.definition, call) {
                        // The result is a number or a `bool`.
                        Ok(all(&mut call.arguments.iter())?.map(|_| Qualifs::NONE))
                    } else {
                        Ok(None)
                    }
                }
            }
        }
        ExpressionKind::Cast(cast) => {
            let is_allowed = match &cast.action {
                // The address a pointer holds is not known until the program runs.
                Some(CastAction::Number { from, .. }) => *from != NumberSource::Address,
                Some(CastAction::Uninhabited) | None => false,
                Some(_) => true,
            };
            if !is_allowed || qualifs(&cast.base, types)?.is_none() {
                return Ok(None);
            }
            of_type()
        }
        ExpressionKind::Unsize(unsize) => qualifs(&unsize.base, types),
        ExpressionKind::FieldAccess(access) => {
            let is_union = !matches!(
                access.kind,
                Some(FieldAccessKind::Struct(_) | FieldAccessKind::Tuple(_))
            );
            if is_union {
                return Ok(None);
            }
            let Some(base) = qualifs(&access.base, types)? else {
                return Ok(None);
            };
            // The value the field is in is dropped whole, so a destructor anywhere in it
            // counts: it would never run for a value that is kept. What can be written
            // to through a reference to the field is the field alone.
            let field = types.of_type(&expression.type_)?;
            Ok(Some(Qualifs {
                needs_drop: base.needs_drop,
                has_interior_mutability: base.has_interior_mutability
                    && field.has_interior_mutability,
            }))
        }
        ExpressionKind::Reference(reference) => borrow_qualifs(reference, types),
        // `*&value` is `value`, which the borrow has checked to be free of everything.
        ExpressionKind::Unary(unary) => {
            let ExpressionKind::Reference(reference) = &strip(&unary.base).kind else {
                return Ok(None);
            };
            if !matches!(unary.op, UnOp::Deref(_)) {
                return Ok(None);
            }
            borrow_qualifs(reference, types)
        }
        ExpressionKind::Assign(_)
        | ExpressionKind::Block(_)
        | ExpressionKind::Break(_)
        | ExpressionKind::Closure(_)
        | ExpressionKind::Continue(_)
        | ExpressionKind::ForLoop(_)
        | ExpressionKind::Loop(_)
        | ExpressionKind::If(_)
        | ExpressionKind::Match(_)
        | ExpressionKind::LocalBindingValue(_)
        | ExpressionKind::Static(_)
        | ExpressionKind::Return(_)
        | ExpressionKind::WhileLoop(_)
        | ExpressionKind::Binary(_)
        | ExpressionKind::Index(_)
        | ExpressionKind::MethodCall(_) => Ok(None),
    }
}

/// `expression` without the parentheses around it.
fn strip(expression: &Expression) -> &Expression {
    match &expression.kind {
        ExpressionKind::Group(group) => strip(&group.inner),
        ExpressionKind::Parenthesized(parenthesized) => strip(&parenthesized.inner),
        _ => expression,
    }
}

/// Whether `call` is an operator applied to numbers, `bool`s or `char`s that cannot fail
/// for a reason only known when it runs.
///
/// An operator of any other type is a call of whatever its `impl` says, and no constant.
fn is_promotable_operator(definition: &FunctionDefinition, call: &CallExpression) -> bool {
    let Some(trait_) = definition.trait_instance() else {
        return false;
    };
    let is_primitive = definition.self_type().is_some_and(|type_| {
        type_.as_numeric().is_some() || type_ == &Type::BOOL || type_ == &Type::CHAR
    });
    if !is_primitive {
        return false;
    }
    let path = trait_.trait_().trait_path();
    let traits = &WELL_KNOWN.traits;
    let always = [
        &traits.add,
        &traits.sub,
        &traits.mul,
        &traits.bit_xor,
        &traits.bit_and,
        &traits.bit_or,
        &traits.shl,
        &traits.shr,
        &traits.neg,
        &traits.not,
        &traits.partial_eq,
        &traits.partial_ord,
    ];
    if always.contains(&path) {
        return true;
    }
    if path != &traits.div && path != &traits.rem {
        return false;
    }
    // Dividing by zero panics, and so does dividing the least number of a signed type by
    // `-1` -- which is not a literal, so it is not let through either.
    let Some(divisor) = call.arguments.get(1) else {
        return false;
    };
    match &strip(divisor).kind {
        ExpressionKind::Literal(literal) => match &literal.literal.syn_repr {
            syn::Lit::Int(value) => value.base10_parse::<u128>().is_ok_and(|value| value != 0),
            syn::Lit::Float(_) => true,
            _ => false,
        },
        _ => false,
    }
}
