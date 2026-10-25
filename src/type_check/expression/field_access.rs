use {
    crate::{
        definitions::{
            FieldsDefinitionKind, Knowns, StructDefinition, SubstitutionContext, UnionDefinition,
        },
        error::{Error, ErrorId, ErrorLevel, Result, ResultCollector, WithErrSpan},
        packages::Definitions,
        scoped,
        type_::{TupleType, Type},
        type_check::{
            context::AnalysisContext,
            expression::{
                Expression,
                deref::{
                    DerefPurpose, MAX_AUTODEREF_STEPS, TypeDerefInfo, deref_lookup,
                    deref_steps_to_expression,
                },
            },
            member_text,
        },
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

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        results.add(self.base.resolve(context));

        // Field access auto-dereferences: look past references, and through `Deref`
        // impls, until a type turns up that has the field. The first matching
        // field is selected.
        //
        // The steps are only collected here, not applied: an access that resolves to
        // nothing should leave the tree as it found it, and the error should name the
        // type the user wrote rather than the deepest one tried.
        let span = self.base_span.clone();
        let mut steps = Vec::new();
        let mut current = self.base.type_().clone();
        let found = loop {
            let field = field_of(
                context.definitions,
                context.knowns,
                context.error_level,
                &current,
                &self.member,
            )
            .or_err_span(&self.base_span);
            match field {
                Ok(Some(found)) => break Some(found),
                Ok(None) => {}
                Err(err) => {
                    results.add(Err(err));
                    return results.into();
                }
            }
            if steps.len() >= MAX_AUTODEREF_STEPS {
                break None;
            }
            let step = results.add_value(deref_lookup(
                context,
                &current,
                self.is_mutable_place,
                DerefPurpose::Auto,
                &span,
            ));
            match step {
                Some(TypeDerefInfo::Step(step)) => {
                    current = step.target.clone();
                    steps.push(step);
                }
                _ => break None,
            }
        };

        let Some((kind, field_type)) = found else {
            match self.base.type_() {
                // Nothing to say yet: the base is still being inferred.
                Type::Unknown(_) => {}
                Type::Struct(_) | Type::Union(_) | Type::Tuple(_) => {
                    results.add(Err(Error::new(
                        ErrorId::UnresolvedName,
                        &self.base_span,
                        format!(
                            "no field `{}` on {}",
                            member_text(&self.member),
                            self.base.type_().description_for_error(),
                        ),
                        "unknown field",
                        context.error_level,
                    )));
                }
                type_ => {
                    results.add(Err(Error::new(
                        ErrorId::ExpectedStruct,
                        &self.base_span,
                        format!("{} doesn't have fields", type_.description_for_error()),
                        "invalid field access",
                        context.error_level,
                    )));
                }
            }
            return results.into();
        };

        let new_base = deref_steps_to_expression(
            context,
            (*self.base).clone(),
            &steps,
            self.is_mutable_place,
            &self.base_span,
        );
        let Some(new_base) = results.add_value(new_base) else {
            return results.into();
        };

        *self.base = new_base;
        self.kind = Some(kind);
        results.add(context.equalize_types(self_type, &self.span, &field_type, None));
        results.into()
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

/// The kind and type of `member` on `type_`, or `None` if it has no such field.
fn field_of(
    context: Definitions<'_>,
    knowns: &Knowns,
    error_level: ErrorLevel,
    type_: &Type,
    member: &syn::Member,
) -> Result<Option<(FieldAccessKind, Type)>> {
    Ok(match type_ {
        Type::Struct(type_) => {
            let definition = type_.struct_definition(context, knowns, error_level)?;
            let field_type = match definition.fields() {
                FieldsDefinitionKind::Named(fields) => match member {
                    syn::Member::Named(ident) => {
                        fields.get(ident).map(|field| field.type_().clone())
                    }
                    syn::Member::Unnamed(_) => None,
                },
                FieldsDefinitionKind::Unnamed(fields) => match member {
                    syn::Member::Named(_) => None,
                    syn::Member::Unnamed(index) => index
                        .index
                        .try_into_type::<usize>()
                        .ok()
                        .and_then(|index| fields.get(index))
                        .map(|field| field.type_().clone()),
                },
                FieldsDefinitionKind::Unit => None,
            };
            field_type.map(|field_type| (FieldAccessKind::Struct(definition.clone()), field_type))
        }
        Type::Union(type_) => {
            let definition = type_.union_definition(context, knowns, error_level)?;
            // A union's fields are always named, so a numbered member never matches one.
            let field_type = match member {
                syn::Member::Named(ident) => definition
                    .fields()
                    .as_named()
                    .and_then(|fields| fields.get(ident))
                    .map(|field| field.type_().clone()),
                syn::Member::Unnamed(_) => None,
            };
            field_type.map(|field_type| (FieldAccessKind::Union(definition.clone()), field_type))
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
            field_type.map(|field_type| (FieldAccessKind::Tuple(type_.clone()), field_type))
        }
        _ => None,
    })
}
