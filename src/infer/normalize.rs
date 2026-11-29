use crate::{
    definitions::{ConstParameterValue, TraitInstance},
    infer::{
        InferTable, Obligation, ObligationCause, Predicate, ProjectionPredicate, TraitPredicate,
        VarOrigin, fold::TypeMap,
    },
    type_::{Type, UnresolvedAssociatedType},
};

/// Something with every associated type in it replaced by an inference variable, and the
/// obligations that will resolve those variables.
#[derive(Debug, Clone)]
pub struct Normalized<T> {
    pub value: T,
    pub obligations: Vec<Obligation>,
}

struct Normalizer<'a> {
    table: &'a mut InferTable,
    cause: &'a ObligationCause,
    depth: usize,
    obligations: Vec<Obligation>,
}

impl Normalizer<'_> {
    fn finish<T>(self, value: T) -> Normalized<T> {
        Normalized {
            value,
            obligations: self.obligations,
        }
    }

    /// The projection with the associated types inside it replaced. It stays a projection
    /// itself.
    fn normalize_parts(
        &mut self,
        projection: &UnresolvedAssociatedType,
    ) -> UnresolvedAssociatedType {
        self.map_projection(projection)
    }
}

fn has_projection(type_: &Type) -> bool {
    type_.all_inner_types().any(Type::is_associated_type)
}

impl TypeMap for Normalizer<'_> {
    fn map_type(&mut self, type_: &Type) -> Type {
        if !has_projection(type_) {
            return type_.clone();
        }
        let Type::AssociatedType(projection) = type_ else {
            return self.map_parts(type_);
        };
        // Innermost first: `<<I as IntoIterator>::IntoIter as Iterator>::Item` is an
        // associated type of whatever the inner one turns out to be.
        let projection = self.normalize_parts(projection);
        let projection = self.table.resolve_projection(&projection);
        if let Some(variable) = self.table.projection_variable(&projection) {
            return variable;
        }
        let value = self.table.fresh_type(VarOrigin::AssociatedType {
            projection: projection.to_string(),
            span: self.cause.span().clone(),
        });
        self.table
            .record_projection(projection.clone(), value.clone());
        self.obligations.push(Obligation::new(
            ProjectionPredicate {
                projection,
                value: value.clone(),
            },
            self.cause.clone(),
            self.depth,
        ));
        value
    }

    fn map_const(&mut self, value: &ConstParameterValue) -> ConstParameterValue {
        value.clone()
    }
}

impl InferTable {
    fn normalizer<'a>(&'a mut self, cause: &'a ObligationCause, depth: usize) -> Normalizer<'a> {
        Normalizer {
            table: self,
            cause,
            depth,
            obligations: Vec::new(),
        }
    }

    /// Replace every associated type in `type_` by a new inference variable, and say what
    /// each variable is with an obligation.
    ///
    /// Nothing is looked up here. `<Vec<u8> as IntoIterator>::Item` becomes a variable
    /// just as `<_ as IntoIterator>::Item` does, and it is when the obligation is
    /// processed that the first one is found to be `u8` and the second one is left to
    /// wait. An associated type nothing more can be said about, `<T as Iterator>::Item`
    /// for a generic `T`, ends up as what its variable is resolved to.
    ///
    /// `depth` is the depth of the obligations this makes.
    pub fn normalize(
        &mut self,
        type_: &Type,
        cause: &ObligationCause,
        depth: usize,
    ) -> Normalized<Type> {
        let mut normalizer = self.normalizer(cause, depth);
        let value = normalizer.map_type(type_);
        normalizer.finish(value)
    }

    /// [`Self::normalize`] for a trait with its generic arguments.
    pub fn normalize_trait(
        &mut self,
        trait_: &TraitInstance,
        cause: &ObligationCause,
        depth: usize,
    ) -> Normalized<TraitInstance> {
        let mut normalizer = self.normalizer(cause, depth);
        let value = normalizer.map_trait(trait_);
        normalizer.finish(value)
    }

    /// [`Self::normalize`] for a predicate. The associated type a projection predicate is
    /// about stays in place: it is the ones inside it, and in the type it is equated to,
    /// that are replaced.
    pub fn normalize_predicate(
        &mut self,
        predicate: &Predicate,
        cause: &ObligationCause,
        depth: usize,
    ) -> Normalized<Predicate> {
        let mut normalizer = self.normalizer(cause, depth);
        let value = match predicate {
            Predicate::Trait(predicate) => Predicate::Trait(TraitPredicate {
                self_type: normalizer.map_type(&predicate.self_type),
                trait_: normalizer.map_trait(&predicate.trait_),
            }),
            Predicate::Projection(predicate) => Predicate::Projection(ProjectionPredicate {
                projection: normalizer.normalize_parts(&predicate.projection),
                value: normalizer.map_type(&predicate.value),
            }),
        };
        normalizer.finish(value)
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::infer::test_utils::{cause, implements, projection, struct_type, trait_item, tuple},
    };

    #[test]
    fn a_type_without_associated_types_is_left_alone() {
        let mut table = InferTable::new();
        let type_ = tuple(vec![Type::U8, Type::new_ref(Type::Str)]);
        let normalized = table.normalize(&type_, &cause(), 0);
        assert_eq!(normalized.value, type_);
        assert!(normalized.obligations.is_empty());
        assert_eq!(table.unresolved_vars().count(), 0);
    }

    #[test]
    fn associated_types_become_variables_innermost_first() {
        let into_iterator = trait_item("IntoIterator", &[]);
        let iterator = trait_item("Iterator", &[]);
        let s = struct_type("S", vec![]);
        let into_iter: Type = projection(s.clone(), &into_iterator, vec![], "IntoIter").into();
        let item: Type = projection(into_iter.clone(), &iterator, vec![], "Item").into();

        let mut table = InferTable::new();
        let normalized = table.normalize(&Type::new_slice(item), &cause(), 3);
        let [inner, outer] = &normalized.obligations[..] else {
            panic!("{:?}", normalized.obligations);
        };
        assert_eq!((inner.depth, outer.depth), (3, 3));
        let Predicate::Projection(inner) = &inner.predicate else {
            panic!("{inner:?}");
        };
        let Predicate::Projection(outer) = &outer.predicate else {
            panic!("{outer:?}");
        };
        assert_eq!(Type::from(inner.projection.clone()), into_iter);
        // The outer one is an associated type of whatever the inner one is.
        assert_eq!(outer.projection.self_type(), &inner.value);
        assert_eq!(normalized.value, Type::new_slice(outer.value.clone()));
        assert!(matches!(
            table.unresolved_vars().next(),
            Some((_, _, VarOrigin::AssociatedType { .. }))
        ));
    }

    #[test]
    fn a_projection_predicate_keeps_its_projection() {
        let iterator = trait_item("Iterator", &[]);
        let s = struct_type("S", vec![]);
        let item = projection(s.clone(), &iterator, vec![], "Item");
        let predicate = Predicate::Projection(ProjectionPredicate {
            projection: item.clone(),
            value: Type::from(item.clone()),
        });
        let mut table = InferTable::new();
        let normalized = table.normalize_predicate(&predicate, &cause(), 0);
        let Predicate::Projection(normalized_predicate) = &normalized.value else {
            panic!("{:?}", normalized.value);
        };
        assert_eq!(normalized_predicate.projection, item);
        assert!(normalized_predicate.value.is_unknown());
        assert_eq!(normalized.obligations.len(), 1);
        let variable = normalized_predicate.value.clone();

        // The same associated type is the same variable wherever it shows up, and the
        // obligation that says what it is was made the first time.
        let bound = implements(Type::from(item), &iterator, vec![]);
        let normalized = table.normalize_predicate(&bound, &cause(), 0);
        let Predicate::Trait(normalized_predicate) = &normalized.value else {
            panic!("{:?}", normalized.value);
        };
        assert_eq!(normalized_predicate.self_type, variable);
        assert!(normalized.obligations.is_empty());
    }

    #[test]
    fn a_variable_made_in_a_snapshot_is_not_reused() {
        let iterator = trait_item("Iterator", &[]);
        let item = Type::from(projection(
            struct_type("S", vec![]),
            &iterator,
            vec![],
            "Item",
        ));
        let mut table = InferTable::new();
        let snapshot = table.snapshot();
        let inside = table.normalize(&item, &cause(), 0);
        table.rollback_to(snapshot);
        let outside = table.normalize(&item, &cause(), 0);
        assert_eq!(inside.obligations.len(), 1);
        assert_eq!(outside.obligations.len(), 1);
        assert_eq!(table.normalize(&item, &cause(), 0).value, outside.value);
    }
}
