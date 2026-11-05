use {
    crate::{
        bail,
        definitions::{StructDefinition, SubstitutionContext},
        error::{Result, ResultCollector, WithErrSpan},
        scoped,
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression},
        well_known::WELL_KNOWN,
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::Ident,
};

/// `start..end`, `start..=end`, or either with a bound left out.
///
/// Kept apart from [`StructOrVariantExpression`](super::StructOrVariantExpression) during
/// analysis, but it is one in all but syntax: each form builds one of the `core::ops::range`
/// structs from its bounds, and is lowered as that struct's literal.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct RangeExpression {
    pub start: Option<Box<Expression>>,
    pub end: Option<Box<Expression>>,
    pub is_inclusive: bool,
    /// The struct this range builds, with its `Idx` parameter set to what analysis infers.
    pub definition: StructDefinition,
    pub span: Span,
}

impl RangeExpression {
    pub fn new(
        span: &Span,
        start: Option<&scoped::Expr>,
        end: Option<&scoped::Expr>,
        is_inclusive: bool,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let types = &WELL_KNOWN.types;
        let path = match (start.is_some(), end.is_some(), is_inclusive) {
            (true, true, false) => &types.range,
            (true, false, false) => &types.range_from,
            (false, true, false) => &types.range_to,
            (false, false, false) => &types.range_full,
            (true, true, true) => &types.range_inclusive,
            (false, true, true) => &types.range_to_inclusive,
            // The parser rejects these before they get here.
            (_, false, true) => bail!(
                context.error_level,
                "inclusive range with no end at {span:?}"
            ),
        };
        let definition = context
            .definitions
            .item_graph
            .struct_item(path)
            .or_err_span(span)?
            .definition(context.definitions, context.error_level)
            .or_err_span(span)?;
        let mapping = context.insert_unknowns_mapping(definition.params());
        let definition = definition
            .substitute_params(context.substitution(&mapping))
            .or_err_span(span)?;

        Ok(Self {
            start: start
                .map(|expr| Expression::new(expr, context))
                .transpose()?
                .map(Box::new),
            end: end
                .map(|expr| Expression::new(expr, context))
                .transpose()?
                .map(Box::new),
            is_inclusive,
            definition,
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        let definition = results.add_value(
            self.definition
                .substitute_params(context.substitution(context.current_type_substitutions))
                .or_err_span(&self.span),
        );
        for limit in [&mut self.start, &mut self.end].into_iter().flatten() {
            results.add(limit.resolve(context));
        }
        if let Some(definition) = definition {
            self.definition = definition;
            results.add(context.equalize_types(
                &Type::Struct(self.definition.as_type()),
                &self.span,
                self_type,
                None,
            ));
            for (name, limit) in self.limits() {
                let field = results.add_value(
                    self.definition
                        .fields()
                        .field_index(&field_member(name))
                        .and_then(|index| self.definition.fields().field_at_index(index))
                        .or_err_span(&limit.span),
                );
                if let Some(field) = field {
                    results.add(context.equalize_types(
                        &limit.type_,
                        &limit.span,
                        field.type_(),
                        None,
                    ));
                }
            }
        }
        results.into()
    }

    /// Each bound that was written, with the name of the field that holds it.
    pub fn limits(&self) -> impl Iterator<Item = (&'static str, &Expression)> {
        [("start", &self.start), ("end", &self.end)]
            .into_iter()
            .filter_map(|(name, bound)| Some((name, bound.as_deref()?)))
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            start: self
                .start
                .as_ref()
                .map(|start| start.substitute_params(context))
                .transpose()?
                .map(Box::new),
            end: self
                .end
                .as_ref()
                .map(|end| end.substitute_params(context))
                .transpose()?
                .map(Box::new),
            is_inclusive: self.is_inclusive,
            definition: self.definition.substitute_params(context)?,
            span: self.span.clone(),
        })
    }
}

/// The member naming a field of one of the range structs.
pub fn field_member(name: &str) -> syn::Member {
    syn::Member::Named(Ident::new(name, Span::call_site()))
}
