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
            SubstitutionContext,
        },
        error::{
            Error, ErrorId, ErrorLevel, Result, ResultCollector, WithErrSpan, unsupported_spanless,
        },
        scoped,
        type_::{EnumType, FloatType, IntegerType, NumericType, RefType, Type},
        type_check::{context::AnalysisContext, expression::Expression},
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
    pub fn substitute_params(&self, mapping: &ParamMapping) -> Self {
        match self {
            CastAction::Unsize(length) => CastAction::Unsize(length.substitute_params(mapping)),
            CastAction::Bits
            | CastAction::Thin
            | CastAction::Number { .. }
            | CastAction::Uninhabited => self.clone(),
        }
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

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        let destination_type = results.add_value(
            self.destination_type
                .substitute_params(context.substitution(context.current_type_substitutions))
                .or_err_span(&self.span),
        );

        results.add(self.base.resolve(context));
        if let Some(destination_type) = destination_type {
            self.destination_type = destination_type;
            results.add(context.equalize_types(
                self_type,
                &self.span,
                &self.destination_type,
                Some(&self.destination_type_span),
            ));
        }
        results.add(self.infer_destination_from_source(context));
        results.add(self.resolve_action(context));
        results.into()
    }

    /// Take the target pointee from the operand, for `x as *mut _` and similar cases.
    ///
    /// The expected type settles the inference variable wherever the cast's own result is
    /// constrained, but a cast feeding another cast -- `self as *mut _ as *mut T` -- imposes
    /// nothing on its operand. Rust arrives at the pointee the same way: it tries the
    /// coercion `&mut T -> *mut T` before the cast rules, and that coercion pins the pointee
    /// to the reference's target. Only a reference source counts, because a pointer source
    /// would be a cast rather than a coercion and casting a pointer may change the pointee.
    fn infer_destination_from_source(&self, context: &mut AnalysisContext<'_>) -> Result<()> {
        let Type::Ref(source) = &self.base.type_ else {
            return Ok(());
        };
        let Some(destination_target) = self.destination_type.pointee() else {
            return Ok(());
        };
        if !destination_target.has_inference_variables() {
            return Ok(());
        }
        let source_target = source.target().clone();
        let destination_target = destination_target.clone();
        context.equalize_types(
            &source_target,
            &self.base.span,
            &destination_target,
            Some(&self.destination_type_span),
        )
    }

    /// Decide what the cast does, once there is enough type information to decide.
    ///
    /// Waiting for both types to settle is what lets `1 as u8` work: an unsuffixed literal
    /// stays an unknown integer until the fallback settles it on `i32`. A generic parameter
    /// counts as settled -- `*const T as usize` is the same cast whatever `T` turns out to
    /// be, and the body is analysed once for all instantiations.
    fn resolve_action(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
        if self.action.is_some()
            || !is_settled(&self.base.type_)
            || !is_settled(&self.destination_type)
        {
            return Ok(());
        }
        let action = resolve_action(&self.base.type_, &self.destination_type, context)
            .or_err_span(&self.as_span)?;
        self.action = Some(action);
        *context.had_progress = true;
        Ok(())
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            base: Box::new(self.base.substitute_params(context)?),
            destination_type: self.destination_type.substitute_params(context)?,
            action: self
                .action
                .as_ref()
                .map(|action| action.substitute_params(context.mapping)),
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
/// substituted per call site, `<T as Tr>::Item` is expected to become a concrete type during
/// this very fixpoint, and committing before it does would pick the wrong action.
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
        return reference_cast(source, source_ref, destination);
    }

    if source.is_pointer() || matches!(source, Type::Fn(_)) {
        return pointer_cast(source, destination, context.knowns);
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
fn reference_cast(source: &Type, source_ref: &RefType, destination: &Type) -> Result<CastAction> {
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

/// Casts with a raw pointer or a function pointer on the left.
fn pointer_cast(source: &Type, destination: &Type, knowns: &Knowns) -> Result<CastAction> {
    // A function pointer is one word, like any thin pointer.
    let source_is_wide = source.pointee().is_some_and(Type::is_unsized);

    if destination.is_ref() {
        return Err(invalid(
            source,
            destination,
            "a raw pointer cannot be cast to a reference; dereference it instead",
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
        Ok(Some(NumberSource::Discriminant(
            definition.discriminant_type(),
        )))
    }
}
