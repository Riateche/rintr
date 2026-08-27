mod const_;
mod ident;
mod literal;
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
        analysis::{LocalBindingIdent, PopulateStackSpaceContext, context::AnalysisContext},
        bail,
        context::InterpreterContext,
        error::{Error, ErrorId, ErrorLevel, Result, unsupported},
        execution::{ExecutionContext, MemoryRef},
        type_::Type,
        value::ValueBox,
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::ops::Range,
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
enum PatternKind {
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pattern {
    kind: PatternKind,
    pub type_: Type,
    pub syn_repr: syn::Pat,
    pub stack_frame_slice: Option<Range<usize>>,
}

impl Pattern {
    /// A pattern introducing one binding of a known type, for an argument the source
    /// doesn't spell out as a pattern (the `self` receiver).
    pub fn new_binding(ident: LocalBindingIdent, type_: Type, syn_repr: syn::PatIdent) -> Self {
        Self {
            kind: NewBindingPattern::new(ident, None, syn_repr.clone()).into(),
            type_,
            syn_repr: syn::Pat::Ident(syn_repr),
            stack_frame_slice: None,
        }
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
                syn::Pat::Type(_pattern) => bail!(context.error_level, "unexpected Pat::Type"),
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
            syn_repr,
            stack_frame_slice: None,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>) -> Result<()> {
        self.type_ = self.type_.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        )?;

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
        value: &ValueBox,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        match &self.kind {
            PatternKind::Const(pattern) => pattern.match_value(value, context),
            PatternKind::StructOrVariant(pattern) => pattern.match_value(value, context),
            PatternKind::NewBinding(pattern) => pattern.match_value(value, context),
            PatternKind::Literal(pattern) => pattern.match_value(value, context),
            PatternKind::Or(pattern) => pattern.match_value(value, context),
            PatternKind::Parenthesized(pattern) => pattern.inner.match_value(value, context),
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
            PatternKind::Tuple(pattern) => pattern.match_value(value, context),
            PatternKind::Wild(_) => Ok(true),
        }
    }

    pub fn match_value2(
        &self,
        value: &MemoryRef,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        let context = &mut ExecutionContext {
            interpreter: context.interpreter,
            frame: context.frame,
            error_level: context.error_level,
            self_stack_frame_slice: self.stack_frame_slice.clone(),
            self_type: Some(&self.type_),
        };
        match &self.kind {
            PatternKind::Const(pattern) => pattern.match_value2(value, context),
            PatternKind::StructOrVariant(pattern) => pattern.match_value2(value, context),
            PatternKind::NewBinding(pattern) => pattern.match_value2(value, context),
            PatternKind::Literal(pattern) => pattern.match_value2(value, context),
            PatternKind::Or(pattern) => pattern.match_value2(value, context),
            PatternKind::Parenthesized(pattern) => pattern.inner.match_value2(value, context),
            PatternKind::Range(pattern) => bail!(unsupported(
                &pattern.syn_repr,
                "range pattern",
                context.error_level
            )),
            PatternKind::Reference(pattern) => pattern.match_value2(value, context),
            // `..` matches whatever the enclosing pattern didn't ask for; the enclosing
            // pattern is what decides which fields that is.
            PatternKind::Rest(_) => Ok(true),
            PatternKind::Slice(pattern) => bail!(unsupported(
                &pattern.syn_repr,
                "slice pattern",
                context.error_level
            )),
            PatternKind::Tuple(pattern) => pattern.match_value2(value, context),
            PatternKind::Wild(_) => Ok(true),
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

    pub fn for_each_pattern(&self, f: &mut impl FnMut(&Pattern)) {
        self.try_for_each_pattern(&mut |pattern| {
            f(pattern);
            Ok(())
        })
        .unwrap();
    }

    /// Call `f` for every binding this pattern introduces.
    pub fn for_each_binding(&self, f: &mut impl FnMut(&LocalBindingIdent)) {
        self.for_each_pattern(&mut |pattern| {
            if let PatternKind::NewBinding(pattern) = &pattern.kind {
                f(pattern.ident());
            }
        });
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            kind: self
                .kind
                .substitute_params(context, span, mapping, error_level)?,
            type_: self
                .type_
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
            stack_frame_slice: None,
        })
    }

    pub fn populate_stack_space(
        &mut self,
        context: &mut PopulateStackSpaceContext<'_>,
    ) -> Result<()> {
        self.try_for_each_pattern_mut(&mut |pattern| {
            match &pattern.kind {
                PatternKind::Const(_) | PatternKind::Literal(_) => {
                    let size = pattern
                        .type_
                        .byte_size(context.interpreter, &pattern.syn_repr.span())?;
                    pattern.stack_frame_slice = Some(context.reserve(size));
                }
                PatternKind::StructOrVariant(_)
                | PatternKind::NewBinding(_)
                | PatternKind::Or(_)
                | PatternKind::Parenthesized(_)
                | PatternKind::Range(_)
                | PatternKind::Reference(_)
                | PatternKind::Rest(_)
                | PatternKind::Slice(_)
                | PatternKind::Tuple(_)
                | PatternKind::Wild(_) => {}
            }
            Ok(())
        })
    }
}

/// Compare two values of the same type for equality, as constant and literal patterns
/// need to. Values are compared by their byte representation, so this only works for
/// types that have one.
pub(crate) fn values_are_equal(
    left: &ValueBox,
    right: &ValueBox,
    span: &impl Spanned,
    context: &ExecutionContext<'_, '_>,
) -> Result<bool> {
    if left.type_() != right.type_() {
        return Ok(false);
    }
    let span = span.span();
    let left = left.try_read(&span)?.to_bytes(context.interpreter, &span)?;
    let right = right
        .try_read(&span)?
        .to_bytes(context.interpreter, &span)?;
    Ok(left == right)
}

impl PatternKind {
    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(match self {
            PatternKind::Const(pattern) => pattern
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            PatternKind::StructOrVariant(pattern) => pattern
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            PatternKind::NewBinding(pattern) => pattern
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            PatternKind::Literal(pattern) => pattern
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            PatternKind::Or(pattern) => pattern
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            PatternKind::Parenthesized(pattern) => pattern
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            PatternKind::Range(pattern) => pattern
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            PatternKind::Reference(pattern) => pattern
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            PatternKind::Rest(pattern) => PatternKind::Rest(pattern.clone()),
            PatternKind::Slice(pattern) => pattern
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            PatternKind::Tuple(pattern) => pattern
                .substitute_params(context, span, mapping, error_level)?
                .into(),
            PatternKind::Wild(pattern) => PatternKind::Wild(pattern.clone()),
        })
    }
}
