use crate::{
    definitions::{ConstParameterValue, ParameterValue, TraitInstance},
    infer::{InferTable, VarId, table::type_variable},
    type_::{
        ArrayType, DynType, EnumType, FnType, PointerType, RefType, StructType, TupleType, Type,
        UnionType, UnresolvedAssociatedType,
    },
};

/// A type could not be [fully resolved](InferTable::fully_resolve): it still mentions
/// `var`, which nothing has determined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unresolved {
    pub var: VarId,
}

impl InferTable {
    /// `type_` with every resolved variable in it, at any depth, replaced by what it was
    /// resolved to. Variables that are still unresolved stay in the result.
    pub fn resolve(&self, type_: &Type) -> Type {
        if !type_.has_unknowns() {
            return type_.clone();
        }
        let type_ = self.shallow_resolve(type_);
        match &type_ {
            Type::Numeric(_)
            | Type::Str
            | Type::Never
            | Type::Parameter(_)
            | Type::Infer
            | Type::Unknown(_)
            | Type::Closure(_) => type_,
            Type::Slice(slice) => Type::new_slice(self.resolve(slice.item())),
            Type::Array(array) => ArrayType::new(
                self.resolve(array.item()),
                self.shallow_resolve_const(array.length()),
            )
            .into(),
            Type::Tuple(tuple) => TupleType::new(self.resolve_types(tuple.fields())).into(),
            Type::Enum(enum_) => EnumType::new(
                enum_.enum_scope_path().clone(),
                self.resolve_values(enum_.params()),
            )
            .into(),
            Type::Struct(struct_) => StructType::new(
                struct_.struct_scope_path().clone(),
                self.resolve_values(struct_.params()),
            )
            .into(),
            Type::Union(union_) => UnionType::new(
                union_.union_scope_path().clone(),
                self.resolve_values(union_.params()),
            )
            .into(),
            Type::Fn(fn_) => FnType::new(
                self.resolve_types(fn_.arguments()),
                self.resolve(fn_.return_type()),
            )
            .into(),
            Type::Ref(ref_) => RefType::new(self.resolve(ref_.target()), ref_.is_mutable()).into(),
            Type::Pointer(pointer) => {
                PointerType::new(self.resolve(pointer.target()), pointer.is_mutable()).into()
            }
            Type::Dyn(dyn_) => DynType::new(
                self.resolve_trait(dyn_.trait_()),
                dyn_.bindings()
                    .map(|(key, value)| (key.clone(), self.resolve(value))),
            )
            .into(),
            Type::AssociatedType(projection) => UnresolvedAssociatedType::new(
                self.resolve(projection.self_type()),
                self.resolve_trait(projection.trait_()),
                projection.ident().clone(),
            )
            .into(),
        }
    }

    /// [`Self::resolve`] for a generic argument.
    pub fn resolve_value(&self, value: &ParameterValue) -> ParameterValue {
        match value {
            ParameterValue::Type(type_) => ParameterValue::Type(self.resolve(type_)),
            ParameterValue::Const(value) => {
                ParameterValue::Const(self.shallow_resolve_const(value))
            }
        }
    }

    /// [`Self::resolve`] for a trait with its generic arguments.
    pub fn resolve_trait(&self, trait_: &TraitInstance) -> TraitInstance {
        TraitInstance::new(
            trait_.trait_().clone(),
            self.resolve_values(trait_.params()),
        )
    }

    fn resolve_types(&self, types: &[Type]) -> Vec<Type> {
        types.iter().map(|type_| self.resolve(type_)).collect()
    }

    fn resolve_values(&self, values: &[ParameterValue]) -> Vec<ParameterValue> {
        values
            .iter()
            .map(|value| self.resolve_value(value))
            .collect()
    }

    /// [`Self::resolve`], for when the result has to be free of variables: at the end of
    /// inference, when what is still unresolved cannot be inferred at all.
    pub fn fully_resolve(&self, type_: &Type) -> Result<Type, Unresolved> {
        let resolved = self.resolve(type_);
        let type_var = resolved
            .all_inner_types()
            .find_map(|inner| type_variable(inner).map(|(var, _)| var));
        if let Some(var) = type_var {
            return Err(Unresolved { var });
        }
        let const_var = resolved
            .all_inner_const_params()
            .find_map(|value| match value {
                ConstParameterValue::Unknown(unknown) => Some(VarId::from(*unknown)),
                _ => None,
            });
        if let Some(var) = const_var {
            return Err(Unresolved { var });
        }
        Ok(resolved)
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::infer::{
            VarKind,
            test_utils::{origin, struct_type, tuple},
        },
    };

    #[test]
    fn resolves_through_chains_at_any_depth() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        let b = table.fresh_type(origin());
        let c = table.fresh_integer(origin());
        let type_ = struct_type("S", vec![Type::new_ref(tuple(vec![a.clone(), Type::BOOL]))]);
        table.unify(&a, &Type::new_slice(b.clone())).unwrap();
        table.unify(&b, &c).unwrap();
        // Still mentions `c`, which is all that is left unresolved.
        assert_eq!(
            table.resolve(&type_),
            struct_type(
                "S",
                vec![Type::new_ref(tuple(vec![
                    Type::new_slice(c.clone()),
                    Type::BOOL
                ]))]
            )
        );

        table.unify(&c, &Type::U8).unwrap();
        assert_eq!(
            table.resolve(&type_),
            struct_type(
                "S",
                vec![Type::new_ref(tuple(vec![
                    Type::new_slice(Type::U8),
                    Type::BOOL
                ]))]
            )
        );
    }

    #[test]
    fn a_type_without_variables_is_returned_as_is() {
        let table = InferTable::new();
        let type_ = tuple(vec![Type::U8, Type::new_ref(Type::BOOL)]);
        assert_eq!(table.resolve(&type_), type_);
        assert_eq!(table.fully_resolve(&type_), Ok(type_));
    }

    #[test]
    fn fully_resolve_names_the_variable_that_is_left() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        let b = table.fresh_type(origin());
        let type_ = tuple(vec![a.clone(), Type::new_ref(b.clone())]);
        table.unify(&a, &Type::U8).unwrap();

        let Err(Unresolved { var }) = table.fully_resolve(&type_) else {
            panic!("`b` is unresolved");
        };
        assert_eq!(Some((var, VarKind::General)), type_variable(&b));
        assert!(table.origin(var).is_some());

        table.unify(&b, &Type::CHAR).unwrap();
        assert_eq!(
            table.fully_resolve(&type_),
            Ok(tuple(vec![Type::U8, Type::new_ref(Type::CHAR)]))
        );
    }

    #[test]
    fn fully_resolve_names_an_unresolved_array_length() {
        let mut table = InferTable::new();
        let length = table.fresh_const(origin());
        let array: Type = ArrayType::new(Type::U8, length.clone()).into();
        let Err(Unresolved { var }) = table.fully_resolve(&array) else {
            panic!("the length is unresolved");
        };
        assert_eq!(table.kind(var), Some(VarKind::Const));

        table
            .unify_const(&length, &ConstParameterValue::from_usize(4))
            .unwrap();
        assert_eq!(
            table.fully_resolve(&array),
            Ok(ArrayType::new(Type::U8, ConstParameterValue::from_usize(4)).into())
        );
    }

    #[test]
    fn only_unbound_variables_are_listed_as_unresolved() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        let b = table.fresh_type(origin());
        let c = table.fresh_type(origin());
        table.unify(&b, &a).unwrap();
        table.unify(&c, &Type::U8).unwrap();
        let unresolved: Vec<_> = table.unresolved_vars().map(|(var, _, _)| var).collect();
        assert_eq!(Some(unresolved[0]), type_variable(&a).map(|(var, _)| var));
        assert_eq!(unresolved.len(), 1);
    }
}
