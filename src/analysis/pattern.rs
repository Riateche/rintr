use {
    crate::{
        analysis::{
            Expression, Literal, LocalBindingIdent, StructOrVariantDefinition,
            function::FunctionAnalysisContext,
        },
        definitions::ConstDefinition,
        error::unsupported,
    },
    anyhow::bail,
    derive_more::From,
};

pub enum SynPatIdentOrPath {
    Ident(syn::PatIdent),
    Path(syn::PatPath),
}

pub enum SynPatStructOrVariant {
    Ident(syn::PatIdent),
    Path(syn::PatPath),
    Struct(syn::PatStruct),
    Tuple(syn::PatTupleStruct),
}

pub struct ConstPattern {
    // NOTE: const patterns cannot depend on type parameters,
    // so we should always be able to resolve it to a concrete const
    // item or trait impl const.
    pub const_definition: ConstDefinition,
    pub syn_repr: SynPatIdentOrPath,
}

pub struct StructOrVariantPattern {
    pub definition: StructOrVariantDefinition,
    pub fields: PatternFields,
    pub syn_repr: SynPatStructOrVariant,
}

pub struct NamedPatternField {
    pub inner: Box<Pattern>,
    pub syn_repr: syn::FieldPat,
}

pub enum PatternFields {
    Named {
        // in syn_repr: rest
        fields: Vec<NamedPatternField>,
        syn_repr: syn::PatStruct,
    },
    Unnamed {
        fields: Vec<Pattern>,
        syn_repr: syn::PatTuple,
    },
    Unit,
}

pub struct NewBindingPattern {
    pub ident: LocalBindingIdent,
    // from syn_repr: by_ref, mutability
    pub subpattern: Option<Box<Pattern>>,
    pub syn_repr: syn::PatIdent,
}

pub struct LiteralPattern {
    pub literal: Literal,
    pub syn_repr: syn::PatLit,
}

impl LiteralPattern {
    pub fn new(
        syn_repr: syn::PatLit,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            literal: Literal::new(syn_repr.lit.clone(), context)?,
            syn_repr,
        })
    }
}

pub struct OrPattern {
    pub cases: Vec<Pattern>,
    pub syn_repr: syn::PatOr,
}

impl OrPattern {
    pub fn new(
        syn_repr: syn::PatOr,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            cases: syn_repr
                .cases
                .iter()
                .cloned()
                .map(|p| Pattern::new(p, context))
                .collect::<anyhow::Result<Vec<_>>>()?,
            syn_repr,
        })
    }
}

pub struct SlicePattern {
    pub elements: Vec<Pattern>,
    pub syn_repr: syn::PatSlice,
}

impl SlicePattern {
    pub fn new(
        syn_repr: syn::PatSlice,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            elements: syn_repr
                .elems
                .iter()
                .cloned()
                .map(|p| Pattern::new(p, context))
                .collect::<anyhow::Result<Vec<_>>>()?,
            syn_repr,
        })
    }
}

pub struct TuplePattern {
    pub fields: Vec<Pattern>,
    pub syn_repr: syn::PatTuple,
}

impl TuplePattern {
    pub fn new(
        syn_repr: syn::PatTuple,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            fields: syn_repr
                .elems
                .iter()
                .cloned()
                .map(|p| Pattern::new(p, context))
                .collect::<anyhow::Result<Vec<_>>>()?,
            syn_repr,
        })
    }
}

pub struct ParenthesizedPattern {
    pub inner: Box<Pattern>,
    pub syn_repr: syn::PatParen,
}

impl ParenthesizedPattern {
    pub fn new(
        syn_repr: syn::PatParen,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            inner: Box::new(Pattern::new((*syn_repr.pat).clone(), context)?),
            syn_repr,
        })
    }
}

pub struct RangePattern {
    pub start: Option<Box<Expression>>,
    // from syn_repr: limits
    pub end: Option<Box<Expression>>,
    pub syn_repr: syn::PatRange,
}

pub struct ReferencePattern {
    // from syn_repr: mutability
    pub inner: Box<Pattern>,
    pub syn_repr: syn::PatReference,
}

impl ReferencePattern {
    pub fn new(
        syn_repr: syn::PatReference,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            inner: Box::new(Pattern::new((*syn_repr.pat).clone(), context)?),
            syn_repr,
        })
    }
}

#[derive(From)]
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

pub struct Pattern {
    // None if not resolved yet.
    pub kind: IntermediatePatternKind,
    pub syn_repr: syn::Pat,
}

pub enum IntermediatePatternKind {
    Resolved(PatternKind),
    // Requires expr or path resolution.
    UnresolvedConst(syn::PatConst),
    UnresolvedIdent(syn::PatIdent),
    UnresolvedType(syn::PatType),
    UnresolvedPath(syn::PatPath),
    UnresolvedRange(syn::PatRange),
    UnresolvedStruct(syn::PatStruct),
    UnresolvedTupleStruct(syn::PatTupleStruct),
}

impl Pattern {
    pub fn new(
        syn_repr: syn::Pat,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> anyhow::Result<Self> {
        let kind = match &syn_repr {
            syn::Pat::Lit(pattern) => IntermediatePatternKind::Resolved(
                LiteralPattern::new(pattern.clone(), context)?.into(),
            ),
            syn::Pat::Or(pattern) => {
                IntermediatePatternKind::Resolved(OrPattern::new(pattern.clone(), context)?.into())
            }
            syn::Pat::Paren(pattern) => IntermediatePatternKind::Resolved(
                ParenthesizedPattern::new(pattern.clone(), context)?.into(),
            ),
            syn::Pat::Reference(pattern) => IntermediatePatternKind::Resolved(
                ReferencePattern::new(pattern.clone(), context)?.into(),
            ),
            syn::Pat::Rest(pattern) => IntermediatePatternKind::Resolved(pattern.clone().into()),
            syn::Pat::Slice(pattern) => IntermediatePatternKind::Resolved(
                SlicePattern::new(pattern.clone(), context)?.into(),
            ),
            syn::Pat::Tuple(pattern) => IntermediatePatternKind::Resolved(
                TuplePattern::new(pattern.clone(), context)?.into(),
            ),
            syn::Pat::Wild(expr) => {
                IntermediatePatternKind::Resolved(PatternKind::Wild(expr.clone()))
            }
            // Requires expr or path resolution.
            syn::Pat::Const(pattern) => IntermediatePatternKind::UnresolvedConst(pattern.clone()),
            syn::Pat::Ident(pattern) => IntermediatePatternKind::UnresolvedIdent(pattern.clone()),
            syn::Pat::Type(pattern) => IntermediatePatternKind::UnresolvedType(pattern.clone()),
            syn::Pat::Path(pattern) => IntermediatePatternKind::UnresolvedPath(pattern.clone()),
            syn::Pat::Range(pattern) => IntermediatePatternKind::UnresolvedRange(pattern.clone()),
            syn::Pat::Struct(pattern) => IntermediatePatternKind::UnresolvedStruct(pattern.clone()),
            syn::Pat::TupleStruct(pattern) => {
                IntermediatePatternKind::UnresolvedTupleStruct(pattern.clone())
            }
            syn::Pat::Macro(_) | syn::Pat::Verbatim(_) | _ => {
                bail!(unsupported(&syn_repr, "pattern"))
            }
        };
        Ok(Self { kind, syn_repr })
    }
}
