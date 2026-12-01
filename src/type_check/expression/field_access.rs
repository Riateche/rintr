use {
    crate::{
        definitions::{
            FieldDefinition, FieldsDefinitionKind, Knowns, StructDefinition, SubstitutionContext,
            UnionDefinition,
        },
        error::{ErrorLevel, Result},
        packages::Definitions,
        scope_path::ScopePath,
        scoped,
        type_::{TupleType, Type},
        type_check::{context::AnalysisContext, expression::Expression},
    },
    cadd::convert::IntoType,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FieldAccessKind {
    Struct(StructDefinition),
    Union(UnionDefinition),
    Tuple(TupleType),
}

impl FieldAccessKind {
    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(match self {
            FieldAccessKind::Struct(definition) => {
                FieldAccessKind::Struct(definition.substitute_params(context)?)
            }
            FieldAccessKind::Union(definition) => {
                FieldAccessKind::Union(definition.substitute_params(context)?)
            }
            FieldAccessKind::Tuple(type_) => {
                FieldAccessKind::Tuple(type_.substitute_params(context)?)
            }
        })
    }
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct FieldAccessExpression {
    pub kind: Option<FieldAccessKind>,
    /// What the field is read from, once auto-deref has been applied to it.
    pub base: Box<Expression>,
    /// Whether the field is written through, so the derefs reaching it need `DerefMut`.
    ///
    /// The deref nodes do not exist until `resolve` inserts them, so unlike everywhere
    /// else the flag cannot be set on them directly. It is recorded here at
    /// construction and handed to each step as it is built.
    pub is_mutable_place: bool,
    pub member: syn::Member,
    /// Span of the base expression, which an unknown field is reported against.
    pub base_span: Span,
    pub span: Span,
}

impl FieldAccessExpression {
    pub fn new(
        span: &Span,
        member: &syn::Member,
        base_span: &Span,
        base: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        Ok(Self {
            base: Box::new(Expression::new(base, context)?),
            kind: None,
            is_mutable_place: false,
            member: member.clone(),
            base_span: base_span.clone(),
            span: span.clone(),
        })
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            kind: self
                .kind
                .as_ref()
                .map(|kind| kind.substitute_params(context))
                .transpose()?,
            base: Box::new(self.base.substitute_params(context)?),
            is_mutable_place: self.is_mutable_place,
            member: self.member.clone(),
            base_span: self.base_span.clone(),
            span: self.span.clone(),
        })
    }
}

/// What looking for a field on one type found.
pub enum FieldLookup {
    Found((FieldAccessKind, Type)),
    /// The field exists, but `scope` may not name it.
    Private,
    Missing,
}

/// The kind and type of `member` on `type_`, as seen from `scope`.
pub fn field_of(
    context: Definitions<'_>,
    knowns: &Knowns,
    error_level: ErrorLevel,
    scope: &ScopePath,
    type_: &Type,
    member: &syn::Member,
) -> Result<FieldLookup> {
    // Whether `scope` may name it, its type, and how it is reached.
    let found = |field: &FieldDefinition, kind| {
        (
            field.visibility().is_visible_in(scope),
            field.type_().clone(),
            kind,
        )
    };
    let lookup = match type_ {
        Type::Struct(type_) => {
            let definition = type_.struct_definition(context, knowns, error_level)?;
            let field = match definition.fields() {
                FieldsDefinitionKind::Named(fields) => match member {
                    syn::Member::Named(ident) => fields.get(ident),
                    syn::Member::Unnamed(_) => None,
                },
                FieldsDefinitionKind::Unnamed(fields) => match member {
                    syn::Member::Named(_) => None,
                    syn::Member::Unnamed(index) => index
                        .index
                        .try_into_type::<usize>()
                        .ok()
                        .and_then(|index| fields.get(index)),
                },
                FieldsDefinitionKind::Unit => None,
            };
            field.map(|field| found(field, FieldAccessKind::Struct(definition.clone())))
        }
        Type::Union(type_) => {
            let definition = type_.union_definition(context, knowns, error_level)?;
            // A union's fields are always named, so a numbered member never matches one.
            let field = match member {
                syn::Member::Named(ident) => definition
                    .fields()
                    .as_named()
                    .and_then(|fields| fields.get(ident)),
                syn::Member::Unnamed(_) => None,
            };
            field.map(|field| found(field, FieldAccessKind::Union(definition.clone())))
        }
        Type::Tuple(type_) => {
            let field_type = match member {
                syn::Member::Named(_) => None,
                syn::Member::Unnamed(index) => index
                    .index
                    .try_into_type::<usize>()
                    .ok()
                    .and_then(|index| type_.fields().get(index).cloned()),
            };
            return Ok(match field_type {
                Some(field_type) => {
                    FieldLookup::Found((FieldAccessKind::Tuple(type_.clone()), field_type))
                }
                None => FieldLookup::Missing,
            });
        }
        _ => None,
    };
    Ok(match lookup {
        Some((true, field_type, kind)) => FieldLookup::Found((kind, field_type)),
        Some((false, ..)) => FieldLookup::Private,
        None => FieldLookup::Missing,
    })
}
