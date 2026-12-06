//! `expr as T`
//!
//! Rust's `as` is a single syntax over a dozen unrelated operations -- truncate an integer,
//! round a float, read an enum's discriminant, widen a pointer with a length, copy an address
//! across. Which one is meant follows entirely from the two types, so it is decided here,
//! once, and lowering carries the answer as a [`CastAction`]. Execution then has nothing left
//! to work out: it performs the action it was given.
//!
//! The legality rules were checked against `rustc` rather than taken from the reference's
//! cast table, which omits the coercion casts -- `true as bool` and `&mut x as &u32` are legal
//! and the table does not list them.

use {
    crate::{
        bail,
        definitions::{
            ConstParameterValue, EnumVariantDiscriminantValue, Knowns, ParamMapping,
            SubstitutionContext, TraitInstance, item_bounds, verify_bound,
        },
        error::{Error, ErrorId, ErrorLevel, Result, WithErrSpan, unsupported_spanless},
        infer::erase_regions,
        packages::Definitions,
        scoped,
        type_::{DynType, EnumType, FloatType, IntegerType, NumericType, RefType, Type},
        type_check::{
            context::AnalysisContext,
            expression::{Expression, deref::coerce_reborrow},
        },
        vtable::vtable,
        well_known::WELL_KNOWN,
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::fmt::{self, Display},
};

/// What an `as` expression does at run time.
///
/// Chosen during type check, which is also where an illegal cast is refused, so every value of
/// this type describes a conversion that can simply be performed: nothing here has to be
/// looked up, inspected or decided again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CastAction {
    /// Copy the bytes unchanged. Source and destination are the same size.
    ///
    /// Pointers of equal width (`*const T as *mut U`), `&T as *const T`, `&mut T as &T`,
    /// function pointers, and every identity cast.
    Bits,
    /// Copy the address word and drop the metadata (if any): conversion from a wide pointer to a thin one.
    /// Conversion from another thin pointer is also allowed.
    Thin,
    /// Copy the address word and append the array's element count: `&[T; N] as &[T]`.
    ///
    /// The length is a [`ConstParameterValue`] so that `&[T; N]` inside a generic body works:
    /// it stays a parameter until the call site substitutes it, as an array's own length does.
    Unsize(ConstParameterValue),
    /// Copy the address word and append a pointer to a vtable: `&S as &dyn Tr`.
    UnsizeToDyn {
        /// The type being erased. It may still be a parameter inside a generic body, in
        /// which case the call site's substitution makes it concrete.
        source: Box<Type>,
        /// The trait object being reached.
        target: Box<DynType>,
        /// Address of the vtable, once `source` is concrete. Filled in by lowering, or by the
        /// substitution that settles `source`. Not serialized: the address will change after restart.
        #[serde(skip)]
        vtable: Option<usize>,
    },
    /// Convert one scalar to another.
    Number {
        from: NumberSource,
        to: NumberTarget,
    },
    /// Nothing: the operand's type has no values, so no execution can arrive here.
    ///
    /// `(return x) as u32` and `e as u32` for an `enum E {}` are both legal Rust and both
    /// unreachable.
    Uninhabited,
}

/// The scalar an `as` expression reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NumberSource {
    Bool,
    Char,
    Integer(IntegerType),
    Float(FloatType),
    /// The address word of a thin pointer or a function pointer.
    Address,
    /// A field-less enum's discriminant, read from the first bytes of its value.
    Discriminant(IntegerType),
    /// A field-less enum that stores no discriminant bytes -- a single variant with no
    /// `#[repr]` -- whose value is therefore known here and occupies nothing at run time.
    Constant(EnumVariantDiscriminantValue),
}

/// The scalar an `as` expression produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NumberTarget {
    Char,
    Integer(IntegerType),
    Float(FloatType),
    /// The address word of a thin pointer.
    Address,
}

impl Display for CastAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CastAction::Bits => write!(f, "bits"),
            CastAction::Thin => write!(f, "thin"),
            CastAction::Unsize(length) => write!(f, "slice[{length}]"),
            CastAction::UnsizeToDyn { target, .. } => write!(f, "{target}"),
            CastAction::Number { to, .. } => write!(f, "{to}"),
            CastAction::Uninhabited => write!(f, "unreachable"),
        }
    }
}

impl Display for NumberTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NumberTarget::Char => write!(f, "char"),
            NumberTarget::Integer(type_) => write!(f, "{type_}"),
            NumberTarget::Float(type_) => write!(f, "{type_}"),
            NumberTarget::Address => write!(f, "addr"),
        }
    }
}

impl CastAction {
    /// Fill in the vtable pointer, once the type being erased is concrete.
    ///
    /// A no-op for every other action, and for a trait object cast in a body that is still
    /// generic: the substitution each call site makes gets another chance at it.
    pub fn resolve_vtable(&self, context: Definitions<'_>, span: &Span) -> Result<Self> {
        let CastAction::UnsizeToDyn {
            source,
            target,
            vtable: None,
        } = self
        else {
            return Ok(self.clone());
        };
        if source.has_params() || target.has_params() {
            return Ok(self.clone());
        }
        let vtable = vtable(
            source,
            target,
            context,
            &Knowns::EMPTY,
            span,
            ErrorLevel::Detailed,
        )?;
        Ok(CastAction::UnsizeToDyn {
            source: source.clone(),
            target: target.clone(),
            vtable: Some(vtable.addr()),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let output = match self {
            CastAction::Unsize(length) => {
                CastAction::Unsize(length.substitute_params(context.mapping))
            }
            CastAction::UnsizeToDyn {
                source,
                target,
                vtable,
            } => CastAction::UnsizeToDyn {
                source: Box::new(source.substitute_params(context)?),
                target: Box::new(target.substitute_params(context)?),
                vtable: *vtable,
            },
            CastAction::Bits
            | CastAction::Thin
            | CastAction::Number { .. }
            | CastAction::Uninhabited => self.clone(),
        };
        Ok(output)
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct CastExpression {
    pub base: Box<Expression>,
    pub destination_type: Type,
    /// What the cast does. `None` until both types have settled.
    pub action: Option<CastAction>,
    /// Span of the target type, reported as the reason for a mismatch.
    pub destination_type_span: Span,
    /// Span of the `as` keyword, which the cast operation is attributed to.
    pub as_span: Span,
    pub span: Span,
}

impl CastExpression {
    pub fn new(
        span: &Span,
        ty: &syn::Type,
        ty_span: &Span,
        as_span: &Span,
        base: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new(base, context)?),
            destination_type: context.parse_type(ty)?,
            action: None,
            destination_type_span: ty_span.clone(),
            as_span: as_span.clone(),
            span: span.clone(),
        })
    }

    /// A cast that is not written in the source: every span it carries is `span`, that of
    /// the expression it wraps.
    ///
    /// The lifetimes of `destination_type` are not kept. The type comes from wherever the
    /// value is going, and a lifetime in the type after an `as` is taken to be one the
    /// source wrote there.
    pub fn inserted(
        base: Expression,
        destination_type: &Type,
        action: CastAction,
        span: &Span,
    ) -> Self {
        Self {
            base: Box::new(base),
            destination_type: erase_regions(destination_type),
            action: Some(action),
            destination_type_span: span.clone(),
            as_span: span.clone(),
            span: span.clone(),
        }
    }

    /// `r as *const T` with `r: &mut T` casts a fresh borrow of the referent, `&mut *r`,
    /// not `r` itself. A `&mut` is not `Copy`, so casting it directly would
    /// move it and leave `r` unusable afterwards. The same goes for the coercions that are
    /// rewritten into casts -- `&mut T` to `*const T`, `*mut T` or `&T`.
    pub fn reborrow_mutable_operand(&mut self) {
        if !matches!(self.destination_type, Type::Pointer(_) | Type::Ref(_)) {
            return;
        }
        if let Some(reborrowed) = coerce_reborrow(&self.base) {
            *self.base = reborrowed;
        }
    }

    /// Decide what the cast does, once there is enough type information to decide.
    ///
    /// Waiting for both types to settle is what lets `1 as u8` work: an unsuffixed literal
    /// stays an unknown integer until the fallback settles it on `i32`. A generic parameter
    /// counts as settled -- `*const T as usize` is the same cast whatever `T` turns out to
    /// be, and the body is analysed once for all instantiations.
    pub fn resolve_action(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
        if self.action.is_some()
            || !is_settled(&self.base.type_)
            || !is_settled(&self.destination_type)
        {
            return Ok(());
        }
        let action = resolve_action(
            &self.base.type_,
            &self.destination_type,
            context,
            &self.destination_type_span,
        )
        .or_err_span(&self.as_span)?;
        self.action = Some(action);
        Ok(())
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context)?),
            destination_type: self.destination_type.substitute_params(context)?,
            action: self
                .action
                .as_ref()
                .map(|action| action.substitute_params(context))
                .transpose()?,
            destination_type_span: self.destination_type_span.clone(),
            as_span: self.as_span.clone(),
            span: self.span.clone(),
        })
    }
}

/// The cast is not one Rust allows.
///
/// Spanless: every refusal points at the same `as` token, so the caller attaches it once
/// rather than every rule carrying a span it does not otherwise need.
fn invalid(source: &Type, destination: &Type, help: &str) -> Error {
    Error::new_spanless_with_secondary(
        ErrorId::InvalidCast,
        format!(
            "unable to cast from {} to {}",
            source.description_for_error(),
            destination.description_for_error()
        ),
        help,
        ErrorLevel::Detailed,
    )
}

const NON_PRIMITIVE: &str = "an `as` expression can only be used to convert between primitive types \
    or to coerce to a specific trait object";

/// Whether a type says enough about itself for a cast to commit to an action.
///
/// An inference variable obviously does not. Neither does an associated type that analysis
/// has not projected yet: unlike a generic parameter, which stays a parameter and is
/// substituted per call site, `<T as Tr>::Item` is expected to become a concrete type while
/// the body is checked, and committing before it does would pick the wrong action.
fn is_settled(type_: &Type) -> bool {
    !type_.has_inference_variables()
        && !type_
            .all_inner_types()
            .any(|inner| matches!(inner, Type::AssociatedType(_)))
}

/// Work out what `source as destination` does, or why it cannot be done.
///
/// The rules are ordered: the coercion casts come before the pointer rules, which come before
/// the scalar rules, because a reference is also a kind of address and would otherwise be
/// caught by the wrong one.
fn resolve_action(
    source: &Type,
    destination: &Type,
    context: &AnalysisContext<'_>,
    destination_type_span: &Span,
) -> Result<CastAction> {
    ensure_supported(source)?;
    ensure_supported(destination)?;

    // An identity cast is legal for every type, primitive or not: `S as S`, `true as bool`,
    // `&u32 as &u32`. Nothing is converted, so the bytes stand as they are.
    if source == destination {
        return Ok(CastAction::Bits);
    }

    // `!` coerces to anything, and no value of it exists to convert.
    if source.is_never() {
        return Ok(CastAction::Uninhabited);
    }

    if let Type::Ref(source_ref) = source {
        return reference_cast(
            source,
            source_ref,
            destination,
            context,
            destination_type_span,
        );
    }

    if source.is_pointer() || matches!(source, Type::Fn(_)) {
        return pointer_cast(source, destination, context, destination_type_span);
    }

    scalar_cast(source, destination, context)
}

/// Refuse a type rintr cannot represent at run time, rather than calling the cast invalid.
fn ensure_supported(type_: &Type) -> Result<()> {
    for inner in type_.all_inner_types() {
        match inner {
            Type::Numeric(NumericType::Float(FloatType::F16)) => {
                bail!(unsupported_spanless("f16 type", ErrorLevel::Detailed))
            }
            Type::Numeric(NumericType::Float(FloatType::F128)) => {
                bail!(unsupported_spanless("f128 type", ErrorLevel::Detailed))
            }
            _ => {}
        }
    }
    Ok(())
}

/// Casts with a reference on the left: the ones Rust calls coercion casts.
fn reference_cast(
    source: &Type,
    source_ref: &RefType,
    destination: &Type,
    context: &AnalysisContext<'_>,
    destination_type_span: &Span,
) -> Result<CastAction> {
    let Some(destination_target) = destination.pointee() else {
        return Err(invalid(source, destination, NON_PRIMITIVE));
    };
    // A shared reference is the weakest thing there is: it yields neither `&mut` nor `*mut`.
    if !source_ref.is_mutable() && (destination.is_ref_mut() || destination.is_ptr_mut()) {
        return Err(invalid(
            source,
            destination,
            "a shared reference cannot be cast to a mutable reference or pointer",
        ));
    }

    let source_target = source_ref.target();

    // `&[T; N] as &[T]`, and the same to `&mut`, `*const` and `*mut`. The address stands as
    // it is and the array's length becomes the pointer's.
    if let (Type::Array(array), Type::Slice(slice)) = (source_target, destination_target)
        && array.item() == slice.item()
    {
        return Ok(CastAction::Unsize(array.length().clone()));
    }

    // `&S as &dyn Tr`, and the same to `&mut`, `*const` and `*mut`. The address remains at the first word
    // is and a pointer to the vtable for `S`'s implementation becomes the metadata.
    if let Type::Dyn(target) = destination_target {
        return unsize_to_dyn(
            source,
            source_target,
            destination,
            target,
            context,
            destination_type_span,
        );
    }

    // `&T as *const T`: the same representation, wide or thin. The pointee must match:
    // `&u32 as *const u8` is not allowed.
    if destination.is_pointer() && source_target == destination_target {
        return Ok(CastAction::Bits);
    }

    // `&[T; N] as *const T`: a pointer to the first element, which is the array's own address.
    if destination.is_pointer()
        && let Type::Array(array) = source_target
        && array.item() == destination_target
    {
        return Ok(CastAction::Bits);
    }

    // `&mut T as &T` (ensured by the mutability check above)
    if destination.is_ref() && source_target == destination_target {
        return Ok(CastAction::Bits);
    }

    Err(invalid(source, destination, NON_PRIMITIVE))
}

/// Reaching a trait object: `&S as &dyn Tr` and its `&mut`/`*const`/`*mut` variants.
///
/// Legal when `S: Tr` bound is satisfied, so it is answered by the same code --
/// which matters inside a generic body, where the source is a parameter and the caller's
/// bounds are the only evidence that it implements the trait.
pub(super) fn unsize_to_dyn(
    source: &Type,
    source_target: &Type,
    destination: &Type,
    target: &DynType,
    context: &AnalysisContext<'_>,
    destination_type_span: &Span,
) -> Result<CastAction> {
    // Going from one trait object to another is trait upcasting: legal Rust, but the vtable
    // the source carries is not the one the destination needs.
    if matches!(source_target, Type::Dyn(_)) {
        return Err(unsupported_spanless(
            "trait upcasting between trait objects",
            ErrorLevel::Detailed,
        ));
    }
    // The data pointer has to be the whole value, with the vtable as the only metadata, so
    // there is nowhere to put a length as well.
    let declared = declared_trait_impls(source_target, context);
    if !is_known_thin(source_target, context.knowns) && !is_sized_by_declaration(source_target) {
        return Err(invalid(
            source,
            destination,
            "only a sized type can be coerced to a trait object",
        ));
    }
    if source_target.has_real_params_or_associated_types() {
        // `verify_bound` would accept this unconditionally: an item's own bound list travels
        // with the item and is verified again per instantiation. A cast's requirement does
        // not travel -- once the call site settles `source`, nothing asks about it again --
        // so it has to be decidable here, either from the caller's bounds or from an impl
        // that already covers the parameter, as a blanket impl does.
        let has_known_impl = context
            .knowns
            .trait_impls(source_target)
            .contains(target.trait_())
            || declared.contains(target.trait_());
        let has_impl = has_known_impl
            || context
                .definitions
                .find_trait_impl(
                    source_target,
                    target.trait_().into(),
                    context.knowns,
                    ErrorLevel::Minimal,
                )
                .is_ok_and(|impl_| impl_.is_some());
        if !has_impl {
            return Err(Error::new_spanless_with_secondary(
                ErrorId::TraitBoundNotSatisfied,
                format!(
                    "the trait bound `{source_target}: {}` is not satisfied",
                    target.trait_()
                ),
                "unsatisfied trait bound",
                ErrorLevel::Detailed,
            )
            .with_detail(destination_type_span, "trait object introduced here"));
        }
    } else {
        verify_bound(
            context.substitution(&ParamMapping::new()),
            source_target,
            target.trait_(),
            destination_type_span,
        )?;
    }
    Ok(CastAction::UnsizeToDyn {
        source: Box::new(source_target.clone()),
        target: Box::new(target.clone()),
        vtable: None,
    })
}

/// Whether a pointer to `pointee` is known to be thin while the body is still generic.
///
/// A pointer is thin when its pointee is `Sized`, and for a type parameter that is what its
/// bounds say: `Sized` is implicit unless the declaration opts out. `core` relies on both
/// answers -- `NonNull::<T>::cast::<U>` casts a `T` that may be wide to a sized `U`.
fn is_known_thin(pointee: &Type, knowns: &Knowns) -> bool {
    match pointee {
        Type::Parameter(_) | Type::AssociatedType(_) => knowns
            .trait_impls(pointee)
            .iter()
            .any(|known| known.trait_().trait_path() == &WELL_KNOWN.traits.sized),
        _ => !pointee.is_unsized(),
    }
}

/// The traits the declaration of an associated type says it implements, when `type_` is
/// one: `type Metadata: Debug + Copy;` makes `<T as Pointee>::Metadata` implement both,
/// whatever `T` is.
fn declared_trait_impls(type_: &Type, context: &AnalysisContext<'_>) -> Vec<TraitInstance> {
    let Type::AssociatedType(projection) = type_ else {
        return Vec::new();
    };
    item_bounds(
        context.definitions,
        projection.self_type(),
        projection.trait_(),
        context.knowns,
        ErrorLevel::Minimal,
    )
    .map(|bounds| bounds.trait_impls(type_))
    .unwrap_or_default()
}

/// Whether `type_` is an associated type that is `Sized` because its declaration does not
/// say `?Sized`: like a type parameter, an associated type is `Sized` unless it opts out.
fn is_sized_by_declaration(type_: &Type) -> bool {
    let Type::AssociatedType(projection) = type_ else {
        return false;
    };
    let trait_ = projection.trait_().trait_();
    let declaration = trait_.syn_item().items.iter().find_map(|item| match item {
        syn::TraitItem::Type(item) if &item.ident == projection.ident() => Some(item),
        _ => None,
    });
    let Some(declaration) = declaration else {
        return false;
    };
    !declaration
        .bounds
        .iter()
        .any(|bound| matches!(bound, syn::TypeParamBound::Trait(bound) if bound.maybe.is_some()))
}

/// Casts with a raw pointer or a function pointer on the left.
fn pointer_cast(
    source: &Type,
    destination: &Type,
    context: &AnalysisContext<'_>,
    destination_type_span: &Span,
) -> Result<CastAction> {
    let knowns = context.knowns;
    // A function pointer is one word, like any thin pointer.
    let source_is_wide = source.pointee().is_some_and(Type::is_unsized);

    if destination.is_ref() {
        return Err(invalid(
            source,
            destination,
            "a raw pointer cannot be cast to a reference; dereference it instead",
        ));
    }

    // Calling an `unsafe fn` needs an unsafe context, and a cast cannot take that away.
    if let (Type::Fn(source_fn), Type::Fn(destination_fn)) = (source, destination)
        && source_fn.is_unsafe()
        && !destination_fn.is_unsafe()
    {
        return Err(invalid(
            source,
            destination,
            "an `unsafe fn` cannot be cast to a safe function pointer",
        ));
    }

    if destination.is_pointer() || matches!(destination, Type::Fn(_)) {
        let destination_is_wide = destination.pointee().is_some_and(Type::is_unsized);
        // A raw pointer unsizes just as a reference does: `*const [T; N] as *const [T]` is a
        // coercion, so the length is known and the thin-to-wide rule below does not apply.
        // Gaining mutability is not a coercion, though, so `*const` stops at `*const`.
        if let (Some(Type::Array(array)), Some(Type::Slice(slice))) =
            (source.pointee(), destination.pointee())
            && array.item() == slice.item()
            && (source.is_ptr_mut() || !destination.is_ptr_mut())
        {
            return Ok(CastAction::Unsize(array.length().clone()));
        }
        // A raw pointer reaches a trait object the same way a reference does, and gaining
        // `mut` is also not allowed here.
        if let (Some(source_target), Some(Type::Dyn(target))) =
            (source.pointee(), destination.pointee())
            && (source.is_ptr_mut() || !destination.is_ptr_mut())
        {
            return unsize_to_dyn(
                source,
                source_target,
                destination,
                target,
                context,
                destination_type_span,
            );
        }
        // The same pointee on both sides is the same width, whatever that width is, so
        // everything the pointer holds carries over.
        if source.pointee() == destination.pointee() {
            return Ok(CastAction::Bits);
        }
        // A thin destination holds the address and nothing else.
        // Taking the first word of the source pointer works both for thin and wide pointers,
        // so one action serves a source of either width,
        // including a source whose width is not settled yet.
        if destination
            .pointee()
            .is_some_and(|pointee| is_known_thin(pointee, knowns))
        {
            return Ok(CastAction::Thin);
        }
        return match (source_is_wide, destination_is_wide) {
            (false, true) => Err(invalid(
                source,
                destination,
                "cannot cast a thin pointer to a wide one: the element count has nowhere to come from",
            )),
            // A wide pointer keeps its address and forgets how many elements it covered.
            (true, false) => Ok(CastAction::Thin),
            _ => Ok(CastAction::Bits),
        };
    }

    if let Some(to) = destination.as_numeric().and_then(NumericType::as_integer) {
        if source_is_wide {
            return Err(invalid(
                source,
                destination,
                "only a thin pointer has an address that fits in an integer",
            ));
        }
        return Ok(CastAction::Number {
            from: NumberSource::Address,
            to: NumberTarget::Integer(*to),
        });
    }

    Err(invalid(source, destination, NON_PRIMITIVE))
}

/// Casts between the primitive scalars, plus an enum's discriminant and integer-to-pointer.
fn scalar_cast(
    source: &Type,
    destination: &Type,
    context: &AnalysisContext<'_>,
) -> Result<CastAction> {
    let from = match source {
        Type::Numeric(NumericType::Bool) => NumberSource::Bool,
        Type::Numeric(NumericType::Char) => NumberSource::Char,
        Type::Numeric(NumericType::Integer(type_)) => NumberSource::Integer(*type_),
        Type::Numeric(NumericType::Float(type_)) => NumberSource::Float(*type_),
        Type::Enum(enum_type) => {
            match enum_as_scalar_source(source, destination, enum_type, context)? {
                Some(from) => from,
                // An enum with no variants satisfies every rule above -- it is field-less,
                // and the destination is an integer -- but it has no value to read and no
                // discriminant to name, because no value of it can exist.
                None => return Ok(CastAction::Uninhabited),
            }
        }
        _ => return Err(invalid(source, destination, NON_PRIMITIVE)),
    };

    // An integer is the only thing that can become a pointer, and only a thin one.
    if destination.is_pointer() || matches!(destination, Type::Fn(_)) {
        if !matches!(from, NumberSource::Integer(_)) {
            return Err(invalid(source, destination, NON_PRIMITIVE));
        }
        if destination.pointee().is_some_and(Type::is_unsized) {
            return Err(invalid(
                source,
                destination,
                "cannot cast an integer to a wide pointer: the element count has nowhere to come from",
            ));
        }
        return Ok(CastAction::Number {
            from,
            to: NumberTarget::Address,
        });
    }

    let to = match destination {
        Type::Numeric(NumericType::Integer(type_)) => NumberTarget::Integer(*type_),
        Type::Numeric(NumericType::Float(type_)) => match from {
            NumberSource::Integer(_) | NumberSource::Float(_) => NumberTarget::Float(*type_),
            // `true as f64` and `'a' as f64` are not casts; a `bool` or `char` reaches a
            // float only through an integer.
            _ => {
                return Err(invalid(
                    source,
                    destination,
                    "a `bool`, `char` or enum can only be cast to an integer",
                ));
            }
        },
        Type::Numeric(NumericType::Char) => match from {
            NumberSource::Integer(IntegerType::U8) => NumberTarget::Char,
            _ => {
                return Err(invalid(
                    source,
                    destination,
                    "only `u8` can be cast to `char`",
                ));
            }
        },
        // `x as bool` is not a cast in any direction; rule 1 already took `true as bool`.
        Type::Numeric(NumericType::Bool) => {
            return Err(invalid(
                source,
                destination,
                "nothing can be cast to `bool`; compare it instead, as in `x != 0`",
            ));
        }
        _ => return Err(invalid(source, destination, NON_PRIMITIVE)),
    };

    Ok(CastAction::Number { from, to })
}

/// Where an enum's discriminant comes from, for `E::A as i32`.
///
/// Only a field-less enum can be cast at all. A single variant with no `#[repr]` stores no
/// discriminant bytes, so its value is not in memory to be read and is taken from the
/// definition instead.
///
/// `None` is for an enum with no variants: the cast is legal -- `rustc` holds an empty enum
/// to the same rules as any other field-less one -- but there is no value for it to read.
fn enum_as_scalar_source(
    source: &Type,
    destination: &Type,
    enum_type: &EnumType,
    context: &AnalysisContext<'_>,
) -> Result<Option<NumberSource>> {
    if !matches!(destination, Type::Numeric(NumericType::Integer(_))) {
        return Err(invalid(
            source,
            destination,
            "an enum can only be cast to an integer",
        ));
    }
    let definition =
        enum_type.enum_definition(context.definitions, &Knowns::EMPTY, ErrorLevel::Detailed)?;
    let variants = definition.variants();
    if !variants.iter().all(|variant| variant.fields().is_unit()) {
        return Err(invalid(
            source,
            destination,
            "only an enum whose variants all have no fields can be cast to an integer",
        ));
    }
    if definition.variants().len() < 2 {
        // Either a single variant, whose discriminant the definition already knows,
        // or unreachable code if there are no variants.
        Ok(variants
            .first()
            .map(|variant| NumberSource::Constant(variant.discriminant())))
    } else {
        Ok(Some(NumberSource::Discriminant(definition.tag_type())))
    }
}
