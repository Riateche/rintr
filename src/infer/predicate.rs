use {
    crate::{
        definitions::{Bound, Bounds, ParamMapping, ParameterValue, Requirement, TraitInstance},
        infer::{
            InferTable, ObligationCause,
            fold::{substitute, substitute_projection, substitute_trait},
            table::type_variable,
        },
        type_::{Type, UnresolvedAssociatedType},
    },
    proc_macro2::Span,
    std::fmt::{self, Display, Formatter},
};

/// `self_type` implements `trait_`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TraitPredicate {
    pub self_type: Type,
    pub trait_: TraitInstance,
}

impl Display for TraitPredicate {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.self_type, self.trait_)
    }
}

/// The associated type `projection` is the type `value`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProjectionPredicate {
    pub projection: UnresolvedAssociatedType,
    pub value: Type,
}

impl ProjectionPredicate {
    /// The predicate that has to hold for the associated type to exist at all.
    pub fn trait_predicate(&self) -> TraitPredicate {
        TraitPredicate {
            self_type: self.projection.self_type().clone(),
            trait_: self.projection.trait_().clone(),
        }
    }
}

impl Display for ProjectionPredicate {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{} == {}", self.projection, self.value)
    }
}

/// Something about types that is either so or not, and that can take knowing more about
/// the types to tell.
#[derive(Debug, Clone, PartialEq, Eq, Hash, derive_more::From)]
pub enum Predicate {
    Trait(TraitPredicate),
    Projection(ProjectionPredicate),
}

impl Predicate {
    /// Whether the predicate mentions an inference variable.
    pub fn has_unknowns(&self) -> bool {
        match self {
            Predicate::Trait(predicate) => {
                predicate.self_type.has_unknowns() || predicate.trait_.has_unknowns()
            }
            Predicate::Projection(predicate) => {
                predicate.projection.self_type().has_unknowns()
                    || predicate.projection.trait_().has_unknowns()
                    || predicate.value.has_unknowns()
            }
        }
    }

    /// The inference variables the predicate mentions, resolved or not.
    pub fn variables(&self) -> Vec<ParameterValue> {
        fn collect(variables: &mut Vec<ParameterValue>, type_: &Type) {
            variables.extend(
                type_
                    .all_inner_types()
                    .filter(|inner| type_variable(inner).is_some())
                    .cloned()
                    .map(ParameterValue::Type),
            );
            variables.extend(
                type_
                    .all_inner_const_params()
                    .filter(|value| value.is_unknown())
                    .cloned()
                    .map(ParameterValue::Const),
            );
        }

        let (self_type, trait_, value) = match self {
            Predicate::Trait(predicate) => (&predicate.self_type, &predicate.trait_, None),
            Predicate::Projection(predicate) => (
                predicate.projection.self_type(),
                predicate.projection.trait_(),
                Some(&predicate.value),
            ),
        };
        let mut variables = Vec::new();
        collect(&mut variables, self_type);
        if let Some(type_) = value {
            collect(&mut variables, type_);
        }
        for arg in trait_.params() {
            match arg {
                ParameterValue::Type(type_) => collect(&mut variables, type_),
                ParameterValue::Const(value) => {
                    if value.is_unknown() {
                        variables.push(ParameterValue::Const(value.clone()));
                    }
                }
                ParameterValue::Region(_) => {}
            }
        }
        variables
    }

    /// The predicate with the generic parameters in it replaced according to `mapping`,
    /// and nothing looked up: see [`substitute`].
    pub fn substitute(&self, mapping: &ParamMapping) -> Predicate {
        match self {
            Predicate::Trait(predicate) => Predicate::Trait(TraitPredicate {
                self_type: substitute(mapping, &predicate.self_type),
                trait_: substitute_trait(mapping, &predicate.trait_),
            }),
            Predicate::Projection(predicate) => Predicate::Projection(ProjectionPredicate {
                projection: substitute_projection(mapping, &predicate.projection),
                value: substitute(mapping, &predicate.value),
            }),
        }
    }
}

impl Display for Predicate {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Predicate::Trait(predicate) => predicate.fmt(f),
            Predicate::Projection(predicate) => predicate.fmt(f),
        }
    }
}

/// A predicate an item declares as a bound, with the place it is declared at.
#[derive(Debug, Clone)]
pub struct BoundPredicate {
    pub predicate: Predicate,
    pub span: Span,
}

/// The bounds of an item as predicates, in the order they are declared in.
pub fn bound_predicates(bounds: &Bounds) -> Vec<BoundPredicate> {
    let mut predicates = Vec::new();
    for bound in bounds.items() {
        match bound {
            Bound::Type {
                type_,
                requirements,
                span,
            } => {
                for trait_ in requirements.iter().filter_map(Requirement::as_trait) {
                    predicates.push(BoundPredicate {
                        predicate: Predicate::Trait(TraitPredicate {
                            self_type: type_.clone(),
                            trait_: trait_.clone(),
                        }),
                        span: span.clone(),
                    });
                }
            }
            Bound::AssociatedType {
                projection,
                value,
                span,
            } => predicates.push(BoundPredicate {
                predicate: Predicate::Projection(ProjectionPredicate {
                    projection: projection.clone(),
                    value: value.clone(),
                }),
                span: span.clone(),
            }),
            // Lifetimes are not for inference to prove.
            Bound::Region { .. } => {}
        }
    }
    predicates
}

/// A predicate that has to hold for the code being checked to be valid.
#[derive(Debug, Clone)]
pub struct Obligation {
    pub predicate: Predicate,
    pub cause: ObligationCause,
    /// How many `impl`s were chosen on the way from the code being checked to this
    /// obligation: 0 for what the code needs itself, 1 for a bound of the `impl` that
    /// satisfies that, and so on.
    pub depth: usize,
}

impl Obligation {
    pub fn new(predicate: impl Into<Predicate>, cause: ObligationCause, depth: usize) -> Self {
        Self {
            predicate: predicate.into(),
            cause,
            depth,
        }
    }
}

impl InferTable {
    /// [`Self::resolve`] for a trait predicate.
    pub fn resolve_trait_predicate(&self, predicate: &TraitPredicate) -> TraitPredicate {
        TraitPredicate {
            self_type: self.resolve(&predicate.self_type),
            trait_: self.resolve_trait(&predicate.trait_),
        }
    }

    /// [`Self::resolve`] for a predicate.
    pub fn resolve_predicate(&self, predicate: &Predicate) -> Predicate {
        match predicate {
            Predicate::Trait(predicate) => {
                Predicate::Trait(self.resolve_trait_predicate(predicate))
            }
            Predicate::Projection(predicate) => Predicate::Projection(ProjectionPredicate {
                projection: self.resolve_projection(&predicate.projection),
                value: self.resolve(&predicate.value),
            }),
        }
    }
}
