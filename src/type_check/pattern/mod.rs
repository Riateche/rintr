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
pub use self::new_binding::NewBindingPattern;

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
        error::{Error, ErrorId, Result, WithErrSpan, unsupported},
        execution::{ExecutionContext, MemoryRef, Place, Projection},
        packages::Definitions,
        type_::Type,
        type_check::{
            LocalId,
            context::AnalysisContext,
            pattern::{new_binding::SynPatIdent, struct_or_variant::PatternField},
        },
    },
    derive_more::From,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, sync::Arc},
    syn::spanned::Spanned,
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
    Try(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ExprTry>,
    ),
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
            SynPat::Try(expr) => expr.to_tokens(tokens),
        }
    }
}

impl SynPat {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynPat::Pat(pat) => pat.span(),
            SynPat::Temporary(expr) => expr.span(),
            SynPat::Try(expr) => expr.span(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pattern {
    kind: PatternKind,
    pub type_: Type,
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
            type_,
            syn_repr: SynPat::Pat(Arc::new(syn::Pat::Wild(syn_repr))),
        }
    }

    pub fn new_tuple_struct_or_variant(
        definition: StructOrVariantDefinition,
        idents: Vec<LocalId>,
        syn_repr: Arc<syn::ExprTry>,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let type_ = definition.as_type();
        let fields = definition.fields().as_unnamed().context(
            context.error_level,
            "only unnamed fields are supported here",
        )?;
        ensure!(
            fields.len() == idents.len(),
            context.error_level,
            "field number mismatch"
        );
        let mut pattern_fields = Vec::new();
        for (field, ident) in fields.iter().zip(idents) {
            pattern_fields.push(PatternField {
                pattern: Box::new(Pattern::new_binding(
                    ident,
                    field.type_().clone(),
                    syn_repr.clone(),
                    context.definitions,
                )),
                field_definition: field.clone(),
                syn_repr: syn_repr.clone().into(),
            });
        }

        Ok(Self {
            is_copy: context.definitions.is_copy(&type_, &Knowns::EMPTY),
            type_,
            kind: PatternKind::StructOrVariant(StructOrVariantPattern {
                definition,
                fields: PatternFields::Unnamed {
                    fields: pattern_fields,
                    syn_repr: syn_repr.clone().into(),
                },
                syn_repr: syn_repr.clone().into(),
            }),
            syn_repr: syn_repr.into(),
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
                syn::Pat::Macro(_) | syn::Pat::Verbatim(_) | _ => {
                    bail!(unsupported(&syn_repr, "pattern", context.error_level))
                }
            },
            type_: Type::Unknown(context.create_unknown_type()),
            is_copy: false,
            syn_repr: Arc::new(syn_repr).into(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
        self.type_ = self
            .type_
            .substitute_params(context.substitution(context.current_type_substitutions))
            .or_err_span(&self.syn_repr.span())?;

        match &mut self.kind {
            PatternKind::Const(pattern) => pattern.resolve(context, &self.type_),
            PatternKind::StructOrVariant(pattern) => pattern.resolve(context, &self.type_),
            PatternKind::NewBinding(pattern) => pattern.resolve(context, &self.type_),
            PatternKind::Literal(pattern) => pattern.resolve(context, &self.type_),
            PatternKind::Or(pattern) => pattern.resolve(context, &self.type_),
            PatternKind::Parenthesized(pattern) => pattern.resolve(context, &self.type_),
            PatternKind::Range(pattern) => {
                bail!(unsupported(&pattern.syn_repr, "range", context.error_level))
            }
            PatternKind::Reference(pattern) => pattern.resolve(context, &self.type_),
            PatternKind::Rest(_pattern) => Ok(()),
            PatternKind::Slice(pattern) => pattern.resolve(context, &self.type_),
            PatternKind::Tuple(pattern) => pattern.resolve(context, &self.type_),
            PatternKind::Wild(_pattern) => Ok(()),
        }
    }

    /// Try to match `value`, adding every binding the pattern introduces to the current
    /// frame. Returns `false` if the value doesn't match, in which case some bindings
    /// may already have been added; the caller only reads them after a match.
    pub fn match_value(
        &self,
        place: &Place,
        value: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        match &self.kind {
            PatternKind::Const(pattern) => pattern.match_value(value, context),
            PatternKind::StructOrVariant(pattern) => pattern.match_value(place, value, context),
            PatternKind::NewBinding(pattern) => {
                pattern.match_value(&self.type_, self.is_copy, place, value, context)
            }
            PatternKind::Literal(pattern) => pattern.match_value(value, context),
            PatternKind::Or(pattern) => pattern.match_value(place, value, context),
            PatternKind::Parenthesized(pattern) => pattern.inner.match_value(place, value, context),
            PatternKind::Range(pattern) => bail!(unsupported(
                &pattern.syn_repr,
                "range pattern",
                context.error_level
            )),
            PatternKind::Reference(pattern) => pattern.match_value(value, context),
            // `..` matches whatever the enclosing pattern didn't ask for; the enclosing
            // pattern is what decides which fields that is.
            PatternKind::Rest(_) => Ok(true),
            PatternKind::Slice(pattern) => bail!(unsupported(
                &pattern.syn_repr,
                "slice pattern",
                context.error_level
            )),
            PatternKind::Tuple(pattern) => pattern.match_value(&self.type_, place, value, context),
            PatternKind::Wild(_) => Ok(true),
        }
    }

    /// Visit every place this pattern moves out of when it matches a value at `base`.
    ///
    /// Mirrors the projections [`match_value`](Self::match_value) builds.
    ///
    /// `f` also receives the type of what lives at each place.
    pub fn for_each_consumed_place(&self, base: &Place, f: &mut impl FnMut(&Place, &Type)) {
        match &self.kind {
            PatternKind::NewBinding(pattern) => {
                if let Some(subpattern) = pattern.subpattern() {
                    subpattern.for_each_consumed_place(base, f);
                }
                // A pattern's type is the type of the value it matches.
                f(base, &self.type_);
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
            PatternKind::Const(_)
            | PatternKind::Literal(_)
            | PatternKind::Range(_)
            | PatternKind::Reference(_)
            | PatternKind::Rest(_)
            | PatternKind::Slice(_)
            | PatternKind::Wild(_) => {}
        }
    }

    pub fn try_for_each_pattern(&self, f: &mut impl FnMut(&Pattern) -> Result<()>) -> Result<()> {
        f(self)?;
        match &self.kind {
            PatternKind::NewBinding(pattern) => {
                if let Some(subpattern) = pattern.subpattern() {
                    subpattern.try_for_each_pattern(f)?;
                }
            }
            PatternKind::StructOrVariant(pattern) => {
                for field in pattern.fields.fields() {
                    field.pattern.try_for_each_pattern(f)?;
                }
            }
            PatternKind::Or(pattern) => {
                for case in &pattern.cases {
                    case.try_for_each_pattern(f)?;
                }
            }
            PatternKind::Parenthesized(pattern) => pattern.inner.try_for_each_pattern(f)?,
            PatternKind::Reference(pattern) => pattern.inner.try_for_each_pattern(f)?,
            PatternKind::Slice(pattern) => {
                for element in &pattern.elements {
                    element.try_for_each_pattern(f)?;
                }
            }
            PatternKind::Tuple(pattern) => {
                for field in &pattern.fields {
                    field.try_for_each_pattern(f)?;
                }
            }
            PatternKind::Const(_)
            | PatternKind::Literal(_)
            | PatternKind::Range(_)
            | PatternKind::Rest(_)
            | PatternKind::Wild(_) => {}
        }
        Ok(())
    }

    pub fn try_for_each_pattern_mut(
        &mut self,
        f: &mut impl FnMut(&mut Pattern) -> Result<()>,
    ) -> Result<()> {
        f(self)?;
        match &mut self.kind {
            PatternKind::NewBinding(pattern) => {
                if let Some(subpattern) = pattern.subpattern_mut() {
                    subpattern.try_for_each_pattern_mut(f)?;
                }
            }
            PatternKind::StructOrVariant(pattern) => {
                for field in pattern.fields.fields_mut() {
                    field.pattern.try_for_each_pattern_mut(f)?;
                }
            }
            PatternKind::Or(pattern) => {
                for case in &mut pattern.cases {
                    case.try_for_each_pattern_mut(f)?;
                }
            }
            PatternKind::Parenthesized(pattern) => pattern.inner.try_for_each_pattern_mut(f)?,
            PatternKind::Reference(pattern) => pattern.inner.try_for_each_pattern_mut(f)?,
            PatternKind::Slice(pattern) => {
                for element in &mut pattern.elements {
                    element.try_for_each_pattern_mut(f)?;
                }
            }
            PatternKind::Tuple(pattern) => {
                for field in &mut pattern.fields {
                    field.try_for_each_pattern_mut(f)?;
                }
            }
            PatternKind::Const(_)
            | PatternKind::Literal(_)
            | PatternKind::Range(_)
            | PatternKind::Rest(_)
            | PatternKind::Wild(_) => {}
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn try_for_each_binding(&self, f: &mut impl FnMut(&LocalId) -> Result<()>) -> Result<()> {
        self.try_for_each_pattern(&mut |pattern| match pattern.kind() {
            PatternKind::NewBinding(pattern) => f(pattern.ident()),
            _ => Ok(()),
        })
    }

    #[allow(dead_code)]
    pub fn for_each_binding(&self, f: &mut impl FnMut(&LocalId)) {
        self.for_each_pattern(&mut |pattern| {
            if let PatternKind::NewBinding(pattern) = pattern.kind() {
                f(pattern.ident())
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
            is_copy,
            syn_repr: self.syn_repr.clone(),
        })
    }

    pub fn kind(&self) -> &PatternKind {
        &self.kind
    }
}

impl PatternKind {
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
