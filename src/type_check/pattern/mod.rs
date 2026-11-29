mod binding_mode;
mod check;
mod const_;
mod ident;
mod literal;
mod lower;
mod new_binding;
mod or;
mod parenthesized;
mod path;
mod range;
mod reference;
mod slice;
mod struct_;
mod struct_or_variant;
mod tuple;
mod tuple_struct;

// `NewBindingPattern` is the one kind the resolver builds directly, for the `self`
// argument of a method.
pub use self::{binding_mode::BindingMode, new_binding::NewBindingPattern};

// Every pattern kind is named here to build `PatternKind`; the kinds themselves stay
// inside this module.
use {
    self::{
        const_::ConstPattern,
        ident::parse_ident_pattern,
        literal::LiteralPattern,
        or::OrPattern,
        parenthesized::ParenthesizedPattern,
        path::parse_path_pattern,
        range::RangePattern,
        reference::ReferencePattern,
        slice::SlicePattern,
        struct_::parse_struct_pattern,
        struct_or_variant::{PatternFields, StructOrVariantPattern},
        tuple::TuplePattern,
        tuple_struct::parse_tuple_struct_pattern,
    },
    crate::{
        Context, bail,
        definitions::{Knowns, StructOrVariantDefinition, SubstitutionContext},
        ensure,
        error::{Error, ErrorId, ErrorLevel, Result, WithErrSpan, unsupported},
        execution::{ExecutionContext, MemoryRef, Place, Projection},
        packages::Definitions,
        type_::{Type, load_pointee},
        type_check::{
            LocalId,
            context::{AnalysisContext, MAX_STRENGTH},
            pattern::{new_binding::SynPatIdent, struct_or_variant::PatternField},
            visit::{Node, NodeMut, visit, visit_mut},
        },
    },
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, sync::Arc},
    syn::{Ident, spanned::Spanned},
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum PatternKind {
    Const(ConstPattern),
    StructOrVariant(StructOrVariantPattern),
    NewBinding(NewBindingPattern),
    Literal(LiteralPattern),
    Or(OrPattern),
    // Keep in representation to handle attributes if needed.
    Parenthesized(ParenthesizedPattern),
    Range(RangePattern),
    Reference(ReferencePattern),
    Rest(syn::PatRest),
    Slice(SlicePattern),
    Tuple(TuplePattern),
    Wild(syn::PatWild),
}

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynPat {
    Pat(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::Pat>,
    ),
    Temporary(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::Expr>,
    ),
    /// A pattern a desugaring built -- the arms of `?`, the `Some(p)` of a `for` loop.
    /// There is no source to quote, so a span is all it carries.
    Generated(Span),
}

impl From<syn::PatIdent> for SynPat {
    fn from(value: syn::PatIdent) -> Self {
        Self::Pat(Arc::new(syn::Pat::Ident(value)))
    }
}

impl quote::ToTokens for SynPat {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        match self {
            SynPat::Pat(pat) => pat.to_tokens(tokens),
            SynPat::Temporary(expr) => expr.to_tokens(tokens),
            SynPat::Generated(span) => Ident::new("__builtin__", span.clone()).to_tokens(tokens),
        }
    }
}

impl SynPat {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynPat::Pat(pat) => pat.span(),
            SynPat::Temporary(expr) => expr.span(),
            SynPat::Generated(span) => Cow::Borrowed(span),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pattern {
    kind: PatternKind,
    /// The type of the value this pattern is matched against.
    pub type_: Type,
    /// The references followed implicitly before the value is matched, outermost first:
    /// whether each is mutable. `Some(x)` matching an `&Option<T>` follows one.
    ///
    /// Only a [peeling](PatternKind::peels_references) pattern has any.
    peeled_steps: Vec<bool>,
    /// Stands in for the type under those references until it is known what they are, so
    /// that the pattern can be resolved in the meantime. Analysis only.
    peeled_type: Type,
    is_copy: bool,
    pub syn_repr: SynPat,
}

impl Pattern {
    /// A pattern introducing one binding of a known type, for an argument the source
    /// doesn't spell out as a pattern (the `self` receiver).
    pub fn new_binding(
        ident: LocalId,
        type_: Type,
        syn_repr: impl Into<SynPat> + Into<SynPatIdent> + Clone,
        definitions: Definitions<'_>,
    ) -> Self {
        Self {
            kind: NewBindingPattern::new(ident, None, syn_repr.clone()).into(),
            // During execution, type should be concrete - no `Knowns` needed.
            // Outside of execution, `is_copy` field is unused.
            is_copy: definitions.is_copy(&type_, &Knowns::EMPTY),
            peeled_steps: Vec::new(),
            peeled_type: type_.clone(),
            type_,
            syn_repr: syn_repr.into(),
        }
    }

    /// A pattern that matches anything and binds nothing.
    pub fn new_wild(type_: Type, span: &Span, definitions: Definitions<'_>) -> Self {
        let syn_repr = syn::PatWild {
            attrs: Vec::new(),
            underscore_token: syn::token::Underscore {
                spans: [span.clone()],
            },
        };
        Self {
            kind: PatternKind::Wild(syn_repr.clone()),
            is_copy: definitions.is_copy(&type_, &Knowns::EMPTY),
            peeled_steps: Vec::new(),
            peeled_type: type_.clone(),
            type_,
            syn_repr: SynPat::Pat(Arc::new(syn::Pat::Wild(syn_repr))),
        }
    }

    pub fn new_tuple_struct_or_variant(
        definition: StructOrVariantDefinition,
        idents: Vec<LocalId>,
        span: &Span,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let fields = definition.fields().as_unnamed().context(
            context.error_level,
            "only unnamed fields are supported here",
        )?;
        ensure!(
            fields.len() == idents.len(),
            context.error_level,
            "field number mismatch"
        );
        let patterns = fields
            .iter()
            .zip(idents)
            .map(|(field, ident)| {
                Pattern::new_binding(
                    ident,
                    field.type_().clone(),
                    span.clone(),
                    context.definitions,
                )
            })
            .collect();
        Self::new_tuple_struct_or_variant_with_patterns(
            definition,
            patterns,
            span,
            context.definitions,
            context.error_level,
        )
    }

    /// A tuple struct or variant pattern whose fields are patterns rather than plain
    /// bindings, for a desugaring that wraps a pattern the source wrote: the `Some(pat)`
    /// a `for` loop matches each item against.
    pub fn new_tuple_struct_or_variant_with_patterns(
        definition: StructOrVariantDefinition,
        patterns: Vec<Pattern>,
        span: &Span,
        definitions: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let type_ = definition.as_type();
        let fields = definition
            .fields()
            .as_unnamed()
            .context(error_level, "only unnamed fields are supported here")?;
        ensure!(
            fields.len() == patterns.len(),
            error_level,
            "field number mismatch"
        );
        let mut pattern_fields = Vec::new();
        for (field, pattern) in fields.iter().zip(patterns) {
            pattern_fields.push(PatternField {
                pattern: Box::new(pattern),
                field_definition: field.clone(),
                syn_repr: span.clone().into(),
            });
        }

        Ok(Self {
            is_copy: definitions.is_copy(&type_, &Knowns::EMPTY),
            peeled_steps: Vec::new(),
            peeled_type: type_.clone(),
            type_,
            kind: PatternKind::StructOrVariant(StructOrVariantPattern {
                definition: definition.into(),
                fields: PatternFields::Unnamed {
                    fields: pattern_fields,
                    syn_repr: span.clone().into(),
                },
                syn_repr: span.clone().into(),
            }),
            syn_repr: span.clone().into(),
        })
    }

    pub fn new(syn_repr: syn::Pat, context: &mut AnalysisContext<'_>) -> Result<Self> {
        Ok(Self {
            kind: match &syn_repr {
                syn::Pat::Lit(pattern) => LiteralPattern::new(pattern.clone(), context)?.into(),
                syn::Pat::Or(pattern) => OrPattern::new(pattern.clone(), context)?.into(),
                syn::Pat::Paren(pattern) => {
                    ParenthesizedPattern::new(pattern.clone(), context)?.into()
                }
                syn::Pat::Reference(pattern) => {
                    ReferencePattern::new(pattern.clone(), context)?.into()
                }
                syn::Pat::Rest(pattern) => pattern.clone().into(),
                syn::Pat::Slice(pattern) => SlicePattern::new(pattern.clone(), context)?.into(),
                syn::Pat::Tuple(pattern) => TuplePattern::new(pattern.clone(), context)?.into(),
                syn::Pat::Wild(expr) => PatternKind::Wild(expr.clone()),
                syn::Pat::Const(pattern) => bail!(Error::new(
                    ErrorId::SyntaxError,
                    pattern,
                    "const blocks cannot be used as patterns",
                    "invalid syntax",
                    context.error_level
                )),
                syn::Pat::Ident(pattern) => parse_ident_pattern(pattern.clone(), context)?,
                syn::Pat::Type(pattern) => bail!(Error::new(
                    ErrorId::Internal,
                    pattern,
                    "unexpected Pat::Type",
                    "not valid here",
                    context.error_level,
                )),
                syn::Pat::Path(pattern) => parse_path_pattern(pattern.clone(), context)?,
                syn::Pat::Range(pattern) => {
                    bail!(unsupported(pattern, "range pattern", context.error_level))
                }
                syn::Pat::Struct(pattern) => parse_struct_pattern(pattern.clone(), context)?,
                syn::Pat::TupleStruct(pattern) => {
                    parse_tuple_struct_pattern(pattern.clone(), context)?
                }
                // A match arm takes its guard apart before it gets here.
                syn::Pat::Guard(_) => {
                    bail!(ErrorLevel::Detailed, "unexpected guard pattern");
                }
                syn::Pat::Macro(_) | syn::Pat::Verbatim(_) | _ => {
                    bail!(unsupported(&syn_repr, "pattern", context.error_level));
                }
            },
            type_: Type::Unknown(context.create_unknown_type()),
            peeled_steps: Vec::new(),
            peeled_type: Type::Unknown(context.create_unknown_type()),
            is_copy: false,
            syn_repr: Arc::new(syn_repr).into(),
        })
    }

    /// `mode` is the default binding mode at this pattern, used when it's not specified
    /// explicitly in the pattern. `None` while that is not decided, which is while some enclosing
    /// pattern doesn't know yet whether it matches a reference.
    pub fn resolve(
        &mut self,
        context: &mut AnalysisContext<'_>,
        mode: Option<BindingMode>,
    ) -> Result<()> {
        let substitution = context.substitution(context.current_type_substitutions);
        self.type_ = self
            .type_
            .substitute_params(substitution)
            .or_err_span(&self.syn_repr.span())?;
        self.peeled_type = self
            .peeled_type
            .substitute_params(substitution)
            .or_err_span(&self.syn_repr.span())?;

        // What the pattern itself is matched against, and the mode below it.
        let (self_type, mode) = if self.kind.peels_references() {
            match self.peel_references(context) {
                Some((peeled_steps, peeled_type)) => {
                    let mode = mode.map(|mode| {
                        peeled_steps
                            .iter()
                            .fold(mode, |mode, is_mutable| mode.behind_reference(*is_mutable))
                    });
                    self.peeled_steps = peeled_steps;
                    self.peeled_type = peeled_type;
                    (&self.peeled_type, mode)
                }
                None => (&self.peeled_type, None),
            }
        } else {
            (&self.type_, mode)
        };

        match &mut self.kind {
            PatternKind::Const(pattern) => pattern.resolve(context, self_type),
            PatternKind::StructOrVariant(pattern) => pattern.resolve(context, self_type, mode),
            PatternKind::NewBinding(pattern) => pattern.resolve(context, self_type, mode),
            PatternKind::Literal(pattern) => pattern.resolve(context, self_type),
            PatternKind::Or(pattern) => pattern.resolve(context, self_type, mode),
            PatternKind::Parenthesized(pattern) => pattern.resolve(context, self_type, mode),
            PatternKind::Range(pattern) => {
                bail!(unsupported(&pattern.syn_repr, "range", context.error_level))
            }
            PatternKind::Reference(pattern) => pattern.resolve(context, self_type),
            PatternKind::Rest(_pattern) => Ok(()),
            PatternKind::Slice(pattern) => pattern.resolve(context, self_type, mode),
            PatternKind::Tuple(pattern) => pattern.resolve(context, self_type, mode),
            PatternKind::Wild(_pattern) => Ok(()),
        }
    }

    /// The references a peeling pattern follows before it matches, and the type under them.
    ///
    /// `None` while that type is not known: it may yet turn out to be one more reference.
    /// The wait ends when the resolver is about to give up, the same way it does for a
    /// [coercion](AnalysisContext::may_still_coerce): a type that is still unknown then is
    /// only ever going to come from the pattern itself, as in
    /// `let (a, b) = Default::default()`.
    fn peel_references(&self, context: &AnalysisContext<'_>) -> Option<(Vec<bool>, Type)> {
        let mut peeled = Vec::new();
        let mut type_ = &self.type_;
        while let Type::Ref(reference) = type_ {
            peeled.push(reference.is_mutable());
            type_ = reference.target();
        }
        let is_known = !is_undetermined(type_);
        let is_giving_up = context.strength >= MAX_STRENGTH || context.ensure_full_resolution;
        (is_known || is_giving_up).then(|| (peeled, type_.clone()))
    }

    /// Try to match `value`, adding every binding the pattern introduces to the current
    /// frame. Returns `false` if the value doesn't match, in which case some bindings
    /// may already have been added; the caller only reads them after a match.
    ///
    /// `value_type` is the type of what lives at `place`, as resolving the place reports it.
    /// It is the pattern's own type except for a slice, which resolves to the `[T; n]` whose
    /// length the reference to it carried. That length exists nowhere else -- not in the
    /// pattern's type, and not in the memory when the elements are zero-sized -- so it is
    /// handed down to the slice pattern that needs it.
    pub fn match_value(
        &self,
        place: &Place,
        value: &MemoryRef,
        value_type: &Type,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        // Follow the references the pattern looks through. A binding is not among the
        // kinds that do, so it always gets the value as it was handed in.
        let peeled;
        let (place, value, value_type) = if self.peeled_steps.is_empty() {
            (place, value, value_type)
        } else {
            let mut current = (place.clone(), value.clone(), value_type.clone());
            for _ in &self.peeled_steps {
                current = dereference(&current.0, &current.1, &current.2, context)?;
            }
            peeled = current;
            (&peeled.0, &peeled.1, &peeled.2)
        };
        match &self.kind {
            PatternKind::Const(pattern) => pattern.match_value(value, context),
            PatternKind::StructOrVariant(pattern) => pattern.match_value(place, value, context),
            PatternKind::NewBinding(pattern) => {
                pattern.match_value(&self.type_, self.is_copy, place, value, value_type, context)
            }
            PatternKind::Literal(pattern) => pattern.match_value(value, context),
            PatternKind::Or(pattern) => pattern.match_value(place, value, value_type, context),
            PatternKind::Parenthesized(pattern) => {
                pattern.inner.match_value(place, value, value_type, context)
            }
            PatternKind::Range(pattern) => bail!(unsupported(
                &pattern.syn_repr,
                "range pattern",
                context.error_level
            )),
            PatternKind::Reference(pattern) => {
                pattern.match_value(place, value, value_type, context)
            }
            // `..` matches whatever the enclosing pattern didn't ask for; the enclosing
            // pattern is what decides which fields that is.
            PatternKind::Rest(_) => Ok(true),
            PatternKind::Slice(pattern) => pattern.match_value(place, value, value_type, context),
            PatternKind::Tuple(pattern) => pattern.match_value(value_type, place, value, context),
            PatternKind::Wild(_) => Ok(true),
        }
    }

    /// Visit every place this pattern moves out of when it matches a value at `base`.
    ///
    /// Mirrors the projections [`match_value`](Self::match_value) builds.
    ///
    /// `f` also receives the type of what lives at each place.
    pub fn for_each_consumed_place(&self, base: &Place, f: &mut impl FnMut(&Place, &Type)) {
        // Nothing is moved out from behind a reference.
        if !self.peeled_steps.is_empty() {
            return;
        }
        match &self.kind {
            PatternKind::NewBinding(pattern) => {
                if let Some(subpattern) = pattern.subpattern() {
                    subpattern.for_each_consumed_place(base, f);
                }
                // A `ref` binding borrows the value rather than moving it.
                if !pattern.is_by_ref() {
                    // A pattern's type is the type of the value it matches.
                    f(base, &self.type_);
                }
            }
            PatternKind::StructOrVariant(pattern) => {
                for field in pattern.fields.fields() {
                    let place = base.clone().project(Projection::Field {
                        index: field.field_definition.index(),
                        name: field.field_definition.ident().cloned(),
                    });
                    field.pattern.for_each_consumed_place(&place, f);
                }
            }
            PatternKind::Tuple(pattern) => {
                for (index, field) in pattern.fields.iter().enumerate() {
                    let place = base
                        .clone()
                        .project(Projection::Field { index, name: None });
                    field.for_each_consumed_place(&place, f);
                }
            }
            // Only one case ever runs, but any of them might, so every place they name has to
            // be tracked.
            PatternKind::Or(pattern) => {
                for case in &pattern.cases {
                    case.for_each_consumed_place(base, f);
                }
            }
            PatternKind::Parenthesized(pattern) => pattern.inner.for_each_consumed_place(base, f),
            PatternKind::Slice(pattern) => pattern.for_each_consumed_place(&self.type_, base, f),
            PatternKind::Const(_)
            | PatternKind::Literal(_)
            | PatternKind::Range(_)
            | PatternKind::Reference(_)
            | PatternKind::Rest(_)
            | PatternKind::Wild(_) => {}
        }
    }

    pub fn try_for_each_pattern(&self, f: &mut impl FnMut(&Pattern) -> Result<()>) -> Result<()> {
        visit(Node::Pattern(self), &mut |node| match node {
            Node::Pattern(pattern) => f(pattern),
            _ => Ok(()),
        })
    }

    pub fn try_for_each_pattern_mut(
        &mut self,
        f: &mut impl FnMut(&mut Pattern) -> Result<()>,
    ) -> Result<()> {
        visit_mut(NodeMut::Pattern(self), &mut |node| match node {
            NodeMut::Pattern(pattern) => f(pattern),
            _ => Ok(()),
        })
    }

    #[allow(dead_code)]
    pub fn try_for_each_binding(&self, f: &mut impl FnMut(&LocalId) -> Result<()>) -> Result<()> {
        self.try_for_each_pattern(&mut |pattern| match pattern.kind() {
            PatternKind::NewBinding(pattern) => f(pattern.local_id()),
            _ => Ok(()),
        })
    }

    #[allow(dead_code)]
    pub fn for_each_binding(&self, f: &mut impl FnMut(&LocalId)) {
        self.for_each_pattern(&mut |pattern| {
            if let PatternKind::NewBinding(pattern) = pattern.kind() {
                f(pattern.local_id())
            }
        })
    }

    pub fn for_each_pattern(&self, f: &mut impl FnMut(&Pattern)) {
        self.try_for_each_pattern(&mut |pattern| {
            f(pattern);
            Ok(())
        })
        .unwrap();
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let type_ = self.type_.substitute_params(context)?;
        // During execution, type should be concrete - no `Knowns` needed.
        // Outside of execution, `is_copy` field is unused.
        let is_copy = context.definitions.is_copy(&type_, &Knowns::EMPTY);
        Ok(Self {
            kind: self.kind.substitute_params(context)?,
            type_,
            peeled_steps: self.peeled_steps.clone(),
            peeled_type: self.peeled_type.substitute_params(context)?,
            is_copy,
            syn_repr: self.syn_repr.clone(),
        })
    }

    pub fn kind(&self) -> &PatternKind {
        &self.kind
    }

    pub(super) fn kind_mut(&mut self) -> &mut PatternKind {
        &mut self.kind
    }
}

/// Whether nothing is known about `type_` yet, not even what kind of type it is.
pub(super) fn is_undetermined(type_: &Type) -> bool {
    matches!(
        type_,
        Type::Unknown(_) | Type::Infer | Type::AssociatedType(_)
    )
}

/// The error for a pattern whose form -- `what`, such as "a tuple pattern" -- rules out the
/// type of the value it is matched against.
///
/// A pattern reports this before it resolves the patterns inside it. The pass that reports
/// errors stops at the first one, and a pattern inside that got no type because of the
/// misfit would fail first, with a message that says nothing about the cause.
pub(super) fn pattern_form_mismatch(
    what: &str,
    matched_type: &Type,
    span: &impl Spanned,
    level: ErrorLevel,
) -> Error {
    Error::new(
        ErrorId::TypeMismatch,
        span,
        format!("type mismatch: expected `{matched_type}`, provided {what}"),
        "type mismatch",
        level,
    )
}

/// Follow the reference in `value`, which lives at `place` and has type `value_type`.
///
/// A slice comes back typed `[T; n]`.
pub(super) fn dereference(
    place: &Place,
    value: &MemoryRef,
    value_type: &Type,
    context: &ExecutionContext<'_, '_>,
) -> Result<(Place, MemoryRef, Type)> {
    let target = value_type.pointee().context(
        ErrorLevel::Detailed,
        "pattern looks through a value that is not a reference",
    )?;
    let (value, value_type) = load_pointee(value, target, context.definitions)?;
    Ok((place.clone().project(Projection::Deref), value, value_type))
}

impl PatternKind {
    /// Whether this pattern, matched against a reference, follows it and matches what is
    /// behind -- as opposed to matching the reference itself.
    ///
    /// These are the patterns that say what the value is made of, which a reference never
    /// is. An or-pattern and parentheses leave the question to the patterns inside them.
    pub fn peels_references(&self) -> bool {
        match self {
            PatternKind::StructOrVariant(_) | PatternKind::Slice(_) | PatternKind::Tuple(_) => true,
            // `"text"` is a reference itself.
            PatternKind::Literal(pattern) => !pattern.is_reference(),
            PatternKind::Const(_)
            | PatternKind::NewBinding(_)
            | PatternKind::Or(_)
            | PatternKind::Parenthesized(_)
            | PatternKind::Range(_)
            | PatternKind::Reference(_)
            | PatternKind::Rest(_)
            | PatternKind::Wild(_) => false,
        }
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(match self {
            PatternKind::Const(pattern) => pattern.substitute_params(context)?.into(),
            PatternKind::StructOrVariant(pattern) => pattern.substitute_params(context)?.into(),
            PatternKind::NewBinding(pattern) => pattern.substitute_params(context)?.into(),
            PatternKind::Literal(pattern) => pattern.substitute_params(context)?.into(),
            PatternKind::Or(pattern) => pattern.substitute_params(context)?.into(),
            PatternKind::Parenthesized(pattern) => pattern.substitute_params(context)?.into(),
            PatternKind::Range(pattern) => pattern.substitute_params(context)?.into(),
            PatternKind::Reference(pattern) => pattern.substitute_params(context)?.into(),
            PatternKind::Rest(pattern) => PatternKind::Rest(pattern.clone()),
            PatternKind::Slice(pattern) => pattern.substitute_params(context)?.into(),
            PatternKind::Tuple(pattern) => pattern.substitute_params(context)?.into(),
            PatternKind::Wild(pattern) => PatternKind::Wild(pattern.clone()),
        })
    }
}
