use {
    crate::{
        Error, ErrorId,
        analysis::{
            Expression, Literal, LocalBindingIdent, StructOrVariantDefinition,
            function::FunctionAnalysisContext,
        },
        binding::Binding,
        definitions::{ConstDefinition, FieldDefinition, FieldsDefinitionKind},
        error::unsupported,
        executor::member_text,
        name_resolver::{
            PathContext, StructVariantOrUnion, ValueDefinition,
            resolve_path_as_struct_variant_or_union, resolve_path_as_value_definition,
        },
        type_::{TupleType, Type},
        value::ValueBox,
    },
    anyhow::{bail, ensure},
    cadd::convert::IntoType,
    derive_more::From,
    proc_macro2::Span,
    std::{borrow::Cow, collections::HashSet},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, From)]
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

#[derive(Debug, Clone)]
pub struct Pattern {
    pub kind: PatternKind,
    pub type_: Type,
    pub syn_repr: syn::Pat,
}

impl Pattern {
    pub fn new(
        syn_repr: syn::Pat,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> anyhow::Result<Self> {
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
                syn::Pat::Type(_pattern) => bail!("unexpected Pat::Type"),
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
        })
    }

    pub fn resolve(&mut self, context: &mut FunctionAnalysisContext<'_>) -> anyhow::Result<()> {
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
}

#[derive(Debug, Clone, From)]
pub enum SynPatIdentOrPath {
    Ident(syn::PatIdent),
    Path(syn::PatPath),
}

impl SynPatIdentOrPath {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynPatIdentOrPath::Ident(pat_ident) => pat_ident.span(),
            SynPatIdentOrPath::Path(expr_path) => expr_path.span(),
        }
    }
}

#[derive(Debug, Clone, From)]
pub enum SynPatStructOrVariant {
    Ident(syn::PatIdent),
    Path(syn::PatPath),
    Struct(syn::PatStruct),
    Tuple(syn::PatTupleStruct),
}

impl SynPatStructOrVariant {
    pub fn span(&self) -> Cow<'_, Span> {
        match self {
            SynPatStructOrVariant::Ident(v) => v.span(),
            SynPatStructOrVariant::Path(v) => v.span(),
            SynPatStructOrVariant::Struct(v) => v.span(),
            SynPatStructOrVariant::Tuple(v) => v.span(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConstPattern {
    // NOTE: const patterns cannot depend on type parameters,
    // so we should always be able to resolve it to a concrete const
    // item or trait impl const.
    pub const_definition: ConstDefinition,
    pub syn_repr: SynPatIdentOrPath,
}

impl ConstPattern {
    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> anyhow::Result<()> {
        self.const_definition = self.const_definition.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        )?;
        context.equalize_types(
            self.const_definition.type_(),
            &self.syn_repr.span(),
            self_type,
            None,
        )
    }
}

#[derive(Debug, Clone)]
pub struct StructOrVariantPattern {
    pub definition: StructOrVariantDefinition,
    pub fields: PatternFields,
    pub syn_repr: SynPatStructOrVariant,
}

impl StructOrVariantPattern {
    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> anyhow::Result<()> {
        self.definition = self.definition.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        )?;
        for field in self.fields.fields_mut() {
            field.resolve(context)?;
        }
        context.equalize_types(
            &self.definition.as_type(),
            &self.syn_repr.span(),
            self_type,
            None,
        )
    }
}

#[derive(Debug, Clone)]
pub struct PatternField {
    pub pattern: Box<Pattern>,
    pub field_definition: FieldDefinition,
    pub syn_repr: SynPatOrPatField,
}

impl PatternField {
    pub fn resolve(&mut self, context: &mut FunctionAnalysisContext<'_>) -> anyhow::Result<()> {
        self.pattern.resolve(context)?;
        context.equalize_types(
            &self.pattern.type_,
            &self.pattern.syn_repr.span(),
            self.field_definition.type_(),
            None,
        )
    }
}

#[derive(Debug, Clone, From)]
pub enum SynPatOrPatField {
    Pat(syn::Pat),
    PatField(syn::FieldPat),
}

#[derive(Debug, Clone)]
pub enum PatternFields {
    Named {
        // in syn_repr: rest
        fields: Vec<PatternField>,
        syn_repr: syn::PatStruct,
    },
    Unnamed {
        fields: Vec<PatternField>,
        syn_repr: SynPatTupleOrNamedStruct,
    },
    Unit,
}

#[derive(Debug, Clone, From)]
pub enum SynPatTupleOrNamedStruct {
    Tuple(syn::PatTupleStruct),
    Named(syn::PatStruct),
}

impl PatternFields {
    pub fn from_tuple_struct_pattern(
        syn_repr: syn::PatTupleStruct,
        definition: &StructOrVariantDefinition,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> anyhow::Result<Self> {
        if let FieldsDefinitionKind::Unnamed(fields) = definition.fields() {
            if fields.len() != syn_repr.elems.len() {
                bail!(Error::new(
                    ErrorId::InvalidPattern,
                    &syn_repr.elems,
                    format!(
                        "this pattern has {} fields, but the corresponding tuple struct has {} fields",
                        syn_repr.elems.len(),
                        fields.len()
                    ),
                    "invalid number of fields",
                    context.error_level
                ));
            }
            let mut output_fields = Vec::new();
            for (syn_pattern, field_definition) in syn_repr.elems.iter().zip(fields) {
                let pattern = Pattern::new(syn_pattern.clone(), context)?;
                output_fields.push(PatternField {
                    pattern: Box::new(pattern),
                    field_definition: field_definition.clone(),
                    syn_repr: syn_pattern.clone().into(),
                });
            }
            Ok(PatternFields::Unnamed {
                fields: output_fields,
                syn_repr: syn_repr.clone().into(),
            })
        } else {
            bail!(Error::new(
                ErrorId::ExpectedTupleStructOrVariant,
                &syn_repr,
                format!(
                    "expected tuple struct or tuple variant, found {}",
                    definition.description_for_error()
                ),
                "not a valid pattern",
                context.error_level,
            ));
        }
    }

    pub fn from_struct_pattern(
        syn_repr: syn::PatStruct,
        definition: &StructOrVariantDefinition,
        context: &mut FunctionAnalysisContext<'_>,
    ) -> anyhow::Result<Self> {
        match definition.fields() {
            FieldsDefinitionKind::Named(fields) => {
                let mut seen = HashSet::new();
                let mut output_fields = Vec::new();
                for field in &syn_repr.fields {
                    let field_definition = match &field.member {
                        syn::Member::Named(ident) => fields.get(ident).cloned(),
                        syn::Member::Unnamed(_) => None,
                    };
                    let field_definition = field_definition.ok_or_else(|| {
                        Error::new(
                            ErrorId::NoSuchField,
                            &field.member,
                            format!(
                                "{} has no field `{}`",
                                definition.description_for_error(),
                                member_text(&field.member)
                            ),
                            "no such field",
                            context.error_level,
                        )
                    })?;
                    output_fields.push(PatternField {
                        pattern: Box::new(Pattern::new((*field.pat).clone(), context)?),
                        field_definition,
                        syn_repr: field.clone().into(),
                    });
                    if !seen.insert(&field.member) {
                        bail!(Error::new(
                            ErrorId::DuplicateField,
                            &field.member,
                            format!(
                                "field `{}` bound multiple times in the pattern",
                                member_text(&field.member)
                            ),
                            "multiple uses of the same field",
                            context.error_level,
                        ));
                    }
                }
                Ok(Self::Named {
                    fields: output_fields,
                    syn_repr,
                })
            }
            FieldsDefinitionKind::Unnamed(fields) => {
                let mut seen = HashSet::new();
                let mut output_fields = Vec::new();
                for field in &syn_repr.fields {
                    let field_definition = match &field.member {
                        syn::Member::Named(_) => None,
                        syn::Member::Unnamed(index) => index
                            .index
                            .try_into_type::<usize>()
                            .ok()
                            .and_then(|index| fields.get(index).cloned()),
                    };
                    let field_definition = field_definition.ok_or_else(|| {
                        Error::new(
                            ErrorId::NoSuchField,
                            &field.member,
                            format!(
                                "{} has no field `{}`",
                                definition.description_for_error(),
                                member_text(&field.member)
                            ),
                            "no such field",
                            context.error_level,
                        )
                    })?;
                    output_fields.push(PatternField {
                        pattern: Box::new(Pattern::new((*field.pat).clone(), context)?),
                        field_definition,
                        syn_repr: field.clone().into(),
                    });
                    if !seen.insert(&field.member) {
                        bail!(Error::new(
                            ErrorId::DuplicateField,
                            &field.member,
                            format!(
                                "field `{}` bound multiple times in the pattern",
                                member_text(&field.member)
                            ),
                            "multiple uses of the same field",
                            context.error_level,
                        ));
                    }
                }
                Ok(Self::Unnamed {
                    fields: output_fields,
                    syn_repr: syn_repr.into(),
                })
            }
            FieldsDefinitionKind::Unit => {
                if let Some(field) = syn_repr.fields.first() {
                    bail!(Error::new(
                        ErrorId::NoSuchField,
                        &field.member,
                        format!(
                            "{} has no field `{}`",
                            definition.description_for_error(),
                            member_text(&field.member)
                        ),
                        "no such field",
                        context.error_level,
                    ));
                }
                Ok(Self::Unit)
            }
        }
    }

    pub fn fields_mut(&mut self) -> &mut [PatternField] {
        match self {
            PatternFields::Named { fields, .. } => fields,
            PatternFields::Unnamed { fields, .. } => fields,
            PatternFields::Unit => &mut [],
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewBindingPattern {
    pub ident: LocalBindingIdent,
    // from syn_repr: by_ref, mutability
    pub subpattern: Option<Box<Pattern>>,
    pub syn_repr: syn::PatIdent,
}

impl NewBindingPattern {
    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> anyhow::Result<()> {
        let frame = context.binding_frames.last_mut()?;
        frame.add_binding(Binding::new(self.ident.clone(), ValueBox::unit()));
        let type_ = context.local_type(&self.ident)?;
        context.equalize_types(&type_, &self.syn_repr.span(), self_type, None)
    }
}

#[derive(Debug, Clone)]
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

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> anyhow::Result<()> {
        self.literal.type_ = self.literal.type_.substitute_params(
            context.interpreter,
            &self.syn_repr.span(),
            context.current_type_substitutions,
            context.error_level,
        )?;
        // TODO: validate type after substitution
        context.equalize_types(&self.literal.type_, &self.syn_repr.span(), self_type, None)
    }
}

#[derive(Debug, Clone)]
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

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> anyhow::Result<()> {
        for case in &mut self.cases {
            case.resolve(context)?;
            context.equalize_types(
                &case.type_,
                &case.syn_repr.span(),
                self_type,
                Some(&self.syn_repr.span()),
            )?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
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

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        _self_type: &Type,
    ) -> anyhow::Result<()> {
        for element in &mut self.elements {
            element.resolve(context)?;
        }
        // TODO: array type inference
        Ok(())
    }
}

#[derive(Debug, Clone)]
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

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> anyhow::Result<()> {
        for field in &mut self.fields {
            field.resolve(context)?;
        }

        if let Type::Tuple(tuple_type) = self_type {
            ensure!(
                tuple_type.fields().len() == self.fields.len(),
                "tuple length mismatch"
            );
            for (field_pattern, self_field_type) in self.fields.iter().zip(tuple_type.fields()) {
                context.equalize_types(
                    &field_pattern.type_,
                    &field_pattern.syn_repr.span(),
                    self_field_type,
                    Some(&self.syn_repr.span()),
                )?;
            }
        } else {
            let expected_types = self.fields.iter().map(|f| f.type_.clone()).collect();
            context.equalize_types(
                &Type::Tuple(TupleType::new(expected_types)),
                &self.syn_repr.span(),
                self_type,
                None,
            )?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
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

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> anyhow::Result<()> {
        self.inner.resolve(context)?;
        context.equalize_types(&self.inner.type_, &self.syn_repr.span(), self_type, None)
    }
}

#[derive(Debug, Clone)]
pub struct RangePattern {
    pub start: Option<Box<Expression>>,
    // from syn_repr: limits
    pub end: Option<Box<Expression>>,
    pub syn_repr: syn::PatRange,
}

#[derive(Debug, Clone)]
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

    pub fn resolve(
        &mut self,
        context: &mut FunctionAnalysisContext<'_>,
        self_type: &Type,
    ) -> anyhow::Result<()> {
        self.inner.resolve(context)?;
        let target = Box::new(self.inner.type_.clone());
        let expected_type = if self.syn_repr.mutability.is_some() {
            Type::RefMut { target }
        } else {
            Type::Ref { target }
        };
        context.equalize_types(&expected_type, &self.syn_repr.span(), self_type, None)
    }
}

pub fn parse_ident_pattern(
    syn_repr: syn::PatIdent,
    context: &mut FunctionAnalysisContext<'_>,
) -> anyhow::Result<PatternKind> {
    let fake_path = syn::Path {
        leading_colon: None,
        segments: [syn::PathSegment {
            ident: syn_repr.ident.clone(),
            arguments: syn::PathArguments::None,
        }]
        .into_iter()
        .collect(),
    };
    let resolved = resolve_path_as_value_definition(
        context.interpreter,
        context.binding_frames,
        &context.scope_path,
        None,
        &fake_path,
        false,
        context.error_level,
    );
    let kind: Option<PatternKind> = match resolved {
        Err(_) => None,
        Ok(ValueDefinition::Local(_)) => {
            bail!("requested ignoring locals, got local anyway");
        }
        // Functions cannot be used in patterns, but they can shadow another
        // struct/variant/const that would be used otherwise, so we can't ignore them
        // during path resolution.
        Ok(ValueDefinition::Function(_)) => None,
        Ok(ValueDefinition::Struct(definition)) => {
            if definition.fields().is_unit() {
                Some(PatternKind::StructOrVariant(StructOrVariantPattern {
                    definition: definition.clone().into(),
                    fields: PatternFields::Unit,
                    syn_repr: syn_repr.clone().into(),
                }))
            } else {
                None
            }
        }
        Ok(ValueDefinition::Variant(definition)) => {
            if definition.fields().is_unit() {
                Some(PatternKind::StructOrVariant(StructOrVariantPattern {
                    definition: definition.clone().into(),
                    fields: PatternFields::Unit,
                    syn_repr: syn_repr.clone().into(),
                }))
            } else {
                None
            }
        }
        Ok(ValueDefinition::Const(definition)) => Some(PatternKind::Const(ConstPattern {
            const_definition: definition.clone(),
            syn_repr: syn_repr.clone().into(),
        })),
    };
    let new_binding_is_forced =
        syn_repr.by_ref.is_some() || syn_repr.mutability.is_some() || syn_repr.subpat.is_some();
    if let Some(kind) = &kind
        && new_binding_is_forced
    {
        let item_text = match kind {
            PatternKind::StructOrVariant(pattern) => match &pattern.definition {
                StructOrVariantDefinition::Struct(_) => "unit structs",
                StructOrVariantDefinition::Variant(_) => "unit variants",
            },
            PatternKind::Const(_) => "consts",
            _ => unreachable!(),
        };
        bail!(Error::new(
            ErrorId::InvalidPattern,
            &syn_repr.ident,
            format!("patterns cannot shadow {item_text}"),
            "name conflict",
            context.error_level
        ));
    }
    if let Some(kind) = kind {
        Ok(kind)
    } else {
        let type_ = Type::Unknown(context.create_unknown_type());
        let frame = context.binding_frames.last_mut()?;
        let binding_ident = LocalBindingIdent::new(syn_repr.ident.clone());
        context.locals.insert(binding_ident.clone(), type_.clone());
        // TODO: don't set binding values during analysis
        frame.add_binding(Binding::new(binding_ident.clone(), ValueBox::unit()));
        Ok(PatternKind::NewBinding(NewBindingPattern {
            ident: binding_ident,
            subpattern: syn_repr
                .subpat
                .as_ref()
                .map(|(_at, pattern)| Pattern::new((**pattern).clone(), context))
                .transpose()?
                .map(Box::new),
            syn_repr,
        }))
    }
}

pub fn parse_path_pattern(
    syn_repr: syn::PatPath,
    context: &mut FunctionAnalysisContext<'_>,
) -> anyhow::Result<PatternKind> {
    let resolved = resolve_path_as_value_definition(
        context.interpreter,
        context.binding_frames,
        &context.scope_path,
        syn_repr.qself.as_ref(),
        &syn_repr.path,
        false,
        context.error_level,
    )?;
    match resolved {
        ValueDefinition::Local(_) => {
            bail!("requested ignoring locals, got local anyway");
        }
        // Functions cannot be used in patterns, but they can shadow another
        // struct/variant/const that would be used otherwise, so we can't ignore them
        // during path resolution.
        ValueDefinition::Function(definition) => bail!(Error::new(
            ErrorId::InvalidPattern,
            &syn_repr,
            format!(
                "expected unit struct, unit variant or constant, found function `{}`",
                definition.ident()
            ),
            "not a valid pattern",
            context.error_level,
        )),
        ValueDefinition::Struct(definition) => {
            if definition.fields().is_unit() {
                Ok(PatternKind::StructOrVariant(StructOrVariantPattern {
                    definition: definition.clone().into(),
                    fields: PatternFields::Unit,
                    syn_repr: syn_repr.clone().into(),
                }))
            } else {
                bail!(Error::new(
                    ErrorId::InvalidPattern,
                    &syn_repr,
                    format!(
                        "expected unit struct, unit variant or constant, found struct `{}`",
                        definition.ident()
                    ),
                    "not a valid pattern",
                    context.error_level,
                ));
            }
        }
        ValueDefinition::Variant(definition) => {
            if definition.fields().is_unit() {
                Ok(PatternKind::StructOrVariant(StructOrVariantPattern {
                    definition: definition.clone().into(),
                    fields: PatternFields::Unit,
                    syn_repr: syn_repr.clone().into(),
                }))
            } else {
                bail!(Error::new(
                    ErrorId::InvalidPattern,
                    &syn_repr,
                    format!(
                        "expected unit struct, unit variant or constant, found enum variant `{}`",
                        definition.ident()
                    ),
                    "not a valid pattern",
                    context.error_level,
                ));
            }
        }
        ValueDefinition::Const(definition) => Ok(PatternKind::Const(ConstPattern {
            const_definition: definition.clone(),
            syn_repr: syn_repr.clone().into(),
        })),
    }
}

pub fn parse_tuple_struct_pattern(
    syn_repr: syn::PatTupleStruct,
    context: &mut FunctionAnalysisContext<'_>,
) -> anyhow::Result<PatternKind> {
    let resolved = resolve_path_as_value_definition(
        context.interpreter,
        context.binding_frames,
        &context.scope_path,
        syn_repr.qself.as_ref(),
        &syn_repr.path,
        false,
        context.error_level,
    )?;
    let definition: StructOrVariantDefinition = match resolved {
        ValueDefinition::Local(_) => {
            bail!("requested ignoring locals, got local anyway");
        }
        // Functions cannot be used in patterns, but they can shadow another
        // struct/variant/const that would be used otherwise, so we can't ignore them
        // during path resolution.
        ValueDefinition::Function(definition) => bail!(Error::new(
            ErrorId::ExpectedTupleStructOrVariant,
            &syn_repr,
            format!(
                "expected tuple struct or tuple variant, found function `{}`",
                definition.ident()
            ),
            "not a valid pattern",
            context.error_level,
        )),
        ValueDefinition::Struct(definition) => definition.into(),
        ValueDefinition::Variant(definition) => definition.into(),
        ValueDefinition::Const(definition) => bail!(Error::new(
            ErrorId::ExpectedTupleStructOrVariant,
            &syn_repr,
            format!(
                "expected tuple struct or tuple variant, found constant `{}`",
                definition.ident()
            ),
            "not a valid pattern",
            context.error_level,
        )),
    };
    Ok(PatternKind::StructOrVariant(StructOrVariantPattern {
        syn_repr: syn_repr.clone().into(),
        fields: PatternFields::from_tuple_struct_pattern(syn_repr, &definition, context)?,
        definition,
    }))
}

pub fn parse_struct_pattern(
    syn_repr: syn::PatStruct,
    context: &mut FunctionAnalysisContext<'_>,
) -> anyhow::Result<PatternKind> {
    let resolved = resolve_path_as_struct_variant_or_union(
        context.interpreter,
        context.binding_frames,
        &context.scope_path,
        syn_repr.qself.as_ref(),
        &syn_repr.path,
        PathContext::Expression,
        context.error_level,
    )?;
    let definition: StructOrVariantDefinition = match resolved {
        StructVariantOrUnion::Struct(struct_type) => struct_type
            .struct_definition(
                context.interpreter,
                &syn_repr.path.span(),
                context.error_level,
            )?
            .into(),
        StructVariantOrUnion::EnumVariant(variant) => variant
            .item
            .definition(context.interpreter, context.error_level)?
            .into(),
    };

    Ok(PatternKind::StructOrVariant(StructOrVariantPattern {
        fields: PatternFields::from_struct_pattern(syn_repr.clone(), &definition, context)?,
        definition,
        syn_repr: syn_repr.clone().into(),
    }))
}
