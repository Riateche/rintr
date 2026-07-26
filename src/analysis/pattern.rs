use crate::{
    analysis::{Expression, Literal, LocalBindingIdent, StructOrVariantDefinition},
    definitions::ConstDefinition,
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

pub struct OrPattern {
    pub cases: Vec<Pattern>,
    pub syn_repr: syn::PatOr,
}

pub struct SlicePattern {
    pub cases: Vec<Pattern>,
    pub syn_repr: syn::PatSlice,
}

pub struct TuplePattern {
    pub field: Vec<Pattern>,
    pub syn_repr: syn::PatTuple,
}

pub struct ParenthesizedPattern {
    pub inner: Box<Pattern>,
    pub syn_repr: syn::PatParen,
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

pub enum PatternKind {
    Const(ConstPattern),
    StructOrVariant(StructOrVariantPattern),
    NewBinding(NewBindingPattern),
    Literal(LiteralPattern),
    Or(OrPattern),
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
    pub kind: Option<PatternKind>,
    pub syn_repr: syn::Pat,
}
