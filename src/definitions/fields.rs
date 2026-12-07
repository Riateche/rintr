//! Fields of structs and enum variants

use {
    crate::{
        bail,
        definitions::{
            ConstParameterValue, Knowns, SubstitutionContext, elision::has_elided_lifetime,
            evaluate_const_param_expr,
        },
        error::{Context, ErrorLevel, Result, WithErrSpan, unsupported},
        execution::MemoryRef,
        init_scopes::parse_visibility,
        layout::{FieldMemoryLayout, WrappingRange},
        namespace::Visibility,
        packages::Definitions,
        path_resolver::PathContext,
        scope_path::ScopePath,
        type_::{
            NumericType, Type, TypeParseContext, missing_lifetime_specifier, syn_type_to_type,
        },
    },
    cadd::convert::IntoType,
    indexmap::IndexMap,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{fmt::Debug, iter},
    syn::{Ident, spanned::Spanned},
};

/// Contents of a struct or enum variant, with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FieldsDefinitionKind {
    // NOTE: IndexMap contains fields in declaration order
    Named(IndexMap<Ident, FieldDefinition>),
    Unnamed(Vec<FieldDefinition>),
    Unit,
}

impl FieldsDefinitionKind {
    pub fn parse(
        context: Definitions<'_>,
        enum_scope_path: &ScopePath,
        item: &syn::Fields,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        match item {
            syn::Fields::Named(fields) => {
                Self::parse_named(context, enum_scope_path, fields, knowns, error_level)
            }
            syn::Fields::Unnamed(fields) => Ok(Self::Unnamed(
                fields
                    .unnamed
                    .iter()
                    .enumerate()
                    .map(|(index, f)| {
                        FieldDefinition::parse(
                            context,
                            enum_scope_path,
                            f,
                            index,
                            knowns,
                            error_level,
                        )
                    })
                    .collect::<Result<Vec<_>>>()?,
            )),
            syn::Fields::Unit => Ok(Self::Unit),
        }
    }

    pub fn parse_named(
        context: Definitions<'_>,
        scope_path: &ScopePath,
        item: &syn::FieldsNamed,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        // NOTE: collect in declaration order.
        let fields = item
            .named
            .iter()
            .enumerate()
            .map(|(index, f)| {
                FieldDefinition::parse(context, scope_path, f, index, knowns, error_level)
                    .map(|f| (f.ident().expect("missing name for named field").clone(), f))
            })
            .collect::<Result<IndexMap<_, _>>>()?;

        Ok(Self::Named(fields))
    }

    pub fn fields<'a>(&'a self) -> Box<dyn Iterator<Item = &'a FieldDefinition> + 'a> {
        match self {
            FieldsDefinitionKind::Named(fields) => Box::new(fields.values()),
            FieldsDefinitionKind::Unnamed(fields) => Box::new(fields.iter()),
            FieldsDefinitionKind::Unit => Box::new(iter::empty()),
        }
    }

    /// Returns `true` if the fields definition kind is [`Unit`].
    ///
    /// [`Unit`]: FieldsDefinitionKind::Unit
    #[must_use]
    pub fn is_unit(&self) -> bool {
        matches!(self, Self::Unit)
    }

    /// Returns `true` if the fields definition kind is [`Unnamed`].
    ///
    /// [`Unnamed`]: FieldsDefinitionKind::Unnamed
    #[must_use]
    #[expect(dead_code)]
    pub fn is_unnamed(&self) -> bool {
        matches!(self, Self::Unnamed(..))
    }

    /// Returns `true` if the fields definition kind is [`Named`].
    ///
    /// [`Named`]: FieldsDefinitionKind::Named
    #[must_use]
    #[expect(dead_code)]
    pub fn is_named(&self) -> bool {
        matches!(self, Self::Named { .. })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        match self {
            Self::Named(fields) => {
                let fields = fields
                    .iter()
                    .map(|(k, v)| v.substitute_params(context).map(|v| (k.clone(), v)))
                    .collect::<Result<IndexMap<_, _>>>()?;
                Ok(Self::Named(fields))
            }
            Self::Unnamed(fields) => {
                let fields = fields
                    .iter()
                    .map(|f| f.substitute_params(context))
                    .collect::<Result<Vec<_>>>()?;
                Ok(Self::Unnamed(fields))
            }
            Self::Unit => Ok(Self::Unit),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            FieldsDefinitionKind::Named(fields) => fields.len(),
            FieldsDefinitionKind::Unnamed(fields) => fields.len(),
            FieldsDefinitionKind::Unit => 0,
        }
    }

    /// The type of the field at `index`, in declaration order.
    pub fn field_at_index(&self, index: usize) -> Result<&FieldDefinition> {
        match self {
            FieldsDefinitionKind::Named(fields) => fields.get_index(index).map(|(_, field)| field),
            FieldsDefinitionKind::Unnamed(fields) => fields.get(index),
            FieldsDefinitionKind::Unit => None,
        }
        .context(ErrorLevel::Detailed, "no such field")
    }

    /// The type of the field at `index`, in declaration order.
    pub fn field_type(&self, index: usize) -> Result<&Type> {
        self.field_at_index(index).map(|f| f.type_())
    }

    /// The name of the field at `index`, or `None` when the fields are unnamed.
    ///
    /// An index past the end is an error, not an unnamed field.
    pub fn field_name(&self, index: usize) -> Result<Option<&Ident>> {
        if index >= self.len() {
            bail!(
                ErrorLevel::Detailed,
                "field index {index} is out of range for {} field(s)",
                self.len()
            );
        }
        match self {
            FieldsDefinitionKind::Named(fields) => {
                Ok(fields.get_index(index).map(|(name, _)| name))
            }
            FieldsDefinitionKind::Unnamed(_) | FieldsDefinitionKind::Unit => Ok(None),
        }
    }

    pub fn field_index(&self, member: &syn::Member) -> Result<usize> {
        self.field_index_inner(member).or_err_span(member)
    }

    fn field_index_inner(&self, member: &syn::Member) -> Result<usize> {
        match (self, member) {
            (FieldsDefinitionKind::Named(fields), syn::Member::Named(ident)) => fields
                .get_index_of(ident)
                .context(ErrorLevel::Detailed, "no such field"),
            (FieldsDefinitionKind::Unnamed(fields), syn::Member::Unnamed(index)) => {
                let index = index
                    .index
                    .cinto_type::<usize>()
                    .context(ErrorLevel::Detailed, "invalid index")?;
                if index >= fields.len() {
                    bail!(ErrorLevel::Detailed, "no such field");
                }
                Ok(index)
            }
            _ => bail!(ErrorLevel::Detailed, "field kind mismatch"),
        }
    }

    /// Render the fields of a value. Offsets and names come from `field_layouts`, so this
    /// does not re-derive the packing rule; `memory` is the whole value, since an enum
    /// variant's field offsets include its discriminant prefix.
    pub fn display(
        &self,
        field_layouts: &[FieldMemoryLayout],
        memory: &MemoryRef,
        context: Definitions<'_>,
    ) -> Result<String> {
        let mut strings = Vec::with_capacity(field_layouts.len());
        for field in field_layouts {
            let size = field
                .layout
                .size
                .context(ErrorLevel::Detailed, "unsized field in display")?;
            let value = field
                .type_
                .display_value(&memory.slice(field.offset..field.offset + size)?, context)?;
            match &field.name {
                Some(name) => strings.push(format!("{name}: {value}")),
                None => strings.push(value),
            }
        }
        match self {
            FieldsDefinitionKind::Named(_) => {
                if strings.is_empty() {
                    return Ok(String::new());
                }
                Ok(format!(" {{ {} }}", strings.iter().format(", ")))
            }
            FieldsDefinitionKind::Unnamed(_) => Ok(format!("({})", strings.iter().format(", "))),
            FieldsDefinitionKind::Unit => Ok(String::new()),
        }
    }

    pub fn as_unnamed(&self) -> Option<&Vec<FieldDefinition>> {
        if let Self::Unnamed(v) = self {
            Some(v)
        } else {
            None
        }
    }

    #[allow(dead_code)]
    pub fn as_named(&self) -> Option<&IndexMap<Ident, FieldDefinition>> {
        if let Self::Named(v) = self {
            Some(v)
        } else {
            None
        }
    }
}

/// Fields of a struct or enum variant, with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldDefinition {
    ident: Option<Ident>,
    type_: Type,
    /// Position of this field within its struct or variant, in declaration order.
    index: usize,
    span: Span,
    /// The values a pattern type allows.
    /// Unstable `u32 is 1..` syntax is represented as
    /// `u32` type and `1..=u32::MAX` valid range.
    /// It influences the memory layout.
    valid_range: Option<WrappingRange>,
    /// Where `value.field` may name this field.
    /// Always `Public` for fields of an enum variant.
    visibility: Visibility,
}

impl FieldDefinition {
    pub fn new(ident: Option<Ident>, type_: Type, index: usize, span: Span) -> Self {
        Self {
            ident,
            type_,
            index,
            span,
            valid_range: None,
            visibility: Visibility::Public,
        }
    }

    pub fn parse(
        context: Definitions<'_>,
        scope_path: &ScopePath,
        item: &syn::Field,
        index: usize,
        knowns: &Knowns,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        if let Some((_eq, default)) = &item.default {
            bail!(unsupported(default, "default field value", error_level));
        }
        let type_ = syn_type_to_type(
            context,
            scope_path,
            &item.ty,
            PathContext::Regular,
            knowns,
            &mut TypeParseContext::default(),
            error_level,
        )?;
        // Nothing a field could take a lifetime from, so it has to be written.
        if has_elided_lifetime(&type_) {
            bail!(missing_lifetime_specifier(&item.ty, error_level));
        }
        let valid_range = match pattern_type(&item.ty) {
            Some(pattern) => Some(
                PatternRangeContext {
                    context,
                    scope_path,
                    knowns,
                    type_: &type_,
                    error_level,
                }
                .valid_range(&pattern.pat)?,
            ),
            None => None,
        };
        let visibility = parse_visibility(context.item_graph, scope_path, &item.vis, error_level)?;
        Ok(Self {
            span: item.span().into_owned(),
            ident: item.ident.clone(),
            index,
            type_,
            valid_range,
            visibility,
        })
    }

    pub fn visibility(&self) -> &Visibility {
        &self.visibility
    }

    pub fn type_(&self) -> &Type {
        &self.type_
    }

    pub fn ident(&self) -> Option<&Ident> {
        self.ident.as_ref()
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn valid_range(&self) -> Option<WrappingRange> {
        self.valid_range
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            ident: self.ident.clone(),
            type_: self.type_.substitute_params(context)?,
            index: self.index,
            span: self.span.clone(),
            valid_range: self.valid_range,
            visibility: self.visibility.clone(),
        })
    }
}

/// The pattern type `type_` is, looking through the groups a macro expansion leaves.
fn pattern_type(type_: &syn::Type) -> Option<&syn::TypePattern> {
    match type_ {
        syn::Type::Pattern(pattern) => Some(pattern),
        syn::Type::Group(group) => pattern_type(&group.elem),
        syn::Type::Paren(paren) => pattern_type(&paren.elem),
        _ => None,
    }
}

/// What turning a pattern type's pattern into the range of values it allows needs.
///
/// Only the shapes `core`'s niche types use are understood: one range (`1..`,
/// `0..=HALF_USIZE`, `0..u32::MAX`), or two that leave a gap of values out between them
/// (`..0 | 1..`, `..-1 | 0..`) -- the shapes a single [`WrappingRange`] can hold.
struct PatternRangeContext<'a, 'b> {
    context: Definitions<'a>,
    scope_path: &'b ScopePath,
    knowns: &'b Knowns,
    /// The pattern type's base type, which every bound is evaluated as.
    type_: &'b Type,
    error_level: ErrorLevel,
}

impl PatternRangeContext<'_, '_> {
    fn valid_range(&self, pattern: &syn::TyPat) -> Result<WrappingRange> {
        let (min, max) = self.bounds(pattern)?;
        match pattern {
            syn::TyPat::Range(range) => {
                let (start, end) = self.range(range, min, max)?;
                Ok(WrappingRange { start, end })
            }
            syn::TyPat::Or(or) => {
                let ranges = or
                    .cases
                    .iter()
                    .map(|case| match case {
                        syn::TyPat::Range(range) => self.range(range, min, max),
                        _ => bail!(self.unsupported(case)),
                    })
                    .collect::<Result<Vec<_>>>()?;
                // Everything below a gap, then everything above it: valid from just past
                // the gap round to just before it.
                match ranges[..] {
                    [(low_start, low_end), (high_start, high_end)]
                        if low_start == min && high_end == max =>
                    {
                        Ok(WrappingRange {
                            start: high_start,
                            end: low_end,
                        })
                    }
                    _ => bail!(self.unsupported(pattern)),
                }
            }
            _ => bail!(self.unsupported(pattern)),
        }
    }

    /// A range's inclusive bounds, as bits of the base type.
    fn range(&self, range: &syn::TyPatRange, min: u128, max: u128) -> Result<(u128, u128)> {
        let start = match &range.start {
            Some(start) => self.bound(&start.expr)?,
            None => min,
        };
        let end = match (&range.end, &range.limits) {
            (Some(end), syn::RangeLimits::Closed(_)) => self.bound(&end.expr)?,
            (Some(end), syn::RangeLimits::HalfOpen(_)) => {
                self.bound(&end.expr)?.wrapping_sub(1) & self.mask()?
            }
            (None, _) => max,
        };
        Ok((start, end))
    }

    /// The lowest and highest value of the base type, as its bits.
    fn bounds(&self, pattern: &syn::TyPat) -> Result<(u128, u128)> {
        match self.type_ {
            Type::Numeric(NumericType::Integer(type_)) => {
                let mask = self.mask()?;
                if type_.is_signed() {
                    Ok((mask / 2 + 1, mask / 2))
                } else {
                    Ok((0, mask))
                }
            }
            Type::Numeric(NumericType::Char) => Ok((0, char::MAX.into())),
            _ => bail!(self.unsupported(pattern)),
        }
    }

    fn mask(&self) -> Result<u128> {
        let size = match self.type_ {
            Type::Numeric(NumericType::Integer(type_)) => type_.byte_size(),
            Type::Numeric(NumericType::Char) => size_of::<char>(),
            _ => bail!(
                ErrorLevel::Detailed,
                "pattern type over the non-scalar `{}`",
                self.type_
            ),
        };
        Ok(u128::MAX >> (128 - 8 * size))
    }

    fn bound(&self, expr: &syn::Expr) -> Result<u128> {
        let value = evaluate_const_param_expr(
            self.context,
            self.scope_path,
            expr,
            self.type_,
            self.knowns,
            self.error_level,
        )?;
        match value {
            ConstParameterValue::Integer(value) => Ok(value.to_bits()),
            ConstParameterValue::Char(value) => Ok(u32::from(value).into()),
            _ => bail!(self.unsupported(expr)),
        }
    }

    fn unsupported(&self, what: &impl Spanned) -> crate::Error {
        unsupported(what, "pattern type", self.error_level)
    }
}
