use {
    crate::{
        definitions::{ConstParameterValue, ParameterValue, TraitInstance},
        infer::{InferTable, VarId, VarKind, table::type_variable},
        type_::Type,
    },
    itertools::Itertools,
};

/// Why two types cannot be the same type.
#[derive(Debug, Clone, PartialEq)]
pub enum UnifyError {
    /// The innermost pair of types that differ: unifying `(u8, &bool)` with `(u8, &char)`
    /// reports `bool` and `char`. Both are resolved as far as they were known when the
    /// mismatch was found.
    Mismatch { expected: Type, found: Type },
    /// A pair of const values that differ, such as the lengths of `[u8; 2]` and `[u8; 3]`.
    ConstMismatch {
        expected: ConstParameterValue,
        found: ConstParameterValue,
    },
    /// `variable` would have to be `type_`, which contains `variable`: a type of infinite
    /// size.
    RecursiveType { variable: Type, type_: Type },
    /// Two different traits, or one trait with arguments that are not of the same kind.
    /// Arguments of the same kind that differ are reported as the pair that differs.
    TraitMismatch {
        expected: TraitInstance,
        found: TraitInstance,
    },
}

impl InferTable {
    /// Make `expected` and `found` the same type, resolving the variables in them as far
    /// as that takes.
    ///
    /// The two sides are treated alike. Their names only say which is which in the error.
    /// When the types cannot be the same, the table is left as it was.
    pub fn unify(&mut self, expected: &Type, found: &Type) -> Result<(), Box<UnifyError>> {
        let snapshot = self.snapshot();
        let result = self.unify_types(expected, found);
        if result.is_ok() {
            self.commit(snapshot);
        } else {
            self.rollback_to(snapshot);
        }
        result
    }

    /// Make `expected` and `found` the same const value.
    pub fn unify_const(
        &mut self,
        expected: &ConstParameterValue,
        found: &ConstParameterValue,
    ) -> Result<(), Box<UnifyError>> {
        let expected = self.shallow_resolve_const(expected);
        let found = self.shallow_resolve_const(found);
        if expected == found {
            return Ok(());
        }
        match (&expected, &found) {
            (
                ConstParameterValue::Unknown(expected_var),
                ConstParameterValue::Unknown(found_var),
            ) => {
                // Which of two variables stands for the other makes no difference. Keeping
                // the older one is what makes the outcome independent of argument order.
                if expected_var.id() > found_var.id() {
                    self.bind_const((*expected_var).into(), found);
                } else {
                    self.bind_const((*found_var).into(), expected);
                }
                Ok(())
            }
            (ConstParameterValue::Unknown(var), _) => {
                self.bind_const((*var).into(), found);
                Ok(())
            }
            (_, ConstParameterValue::Unknown(var)) => {
                self.bind_const((*var).into(), expected);
                Ok(())
            }
            _ => Err(Box::new(UnifyError::ConstMismatch { expected, found })),
        }
    }

    /// Make `expected` and `found` the same trait with the same arguments.
    ///
    /// When they cannot be the same, the table is left as it was.
    pub fn unify_trait(
        &mut self,
        expected: &TraitInstance,
        found: &TraitInstance,
    ) -> Result<(), Box<UnifyError>> {
        let snapshot = self.snapshot();
        let result = self.unify_trait_args(expected, found);
        if result.is_ok() {
            self.commit(snapshot);
        } else {
            self.rollback_to(snapshot);
        }
        result
    }

    fn unify_trait_args(
        &mut self,
        expected: &TraitInstance,
        found: &TraitInstance,
    ) -> Result<(), Box<UnifyError>> {
        let mismatch = |table: &Self| {
            Box::new(UnifyError::TraitMismatch {
                expected: table.resolve_trait(expected),
                found: table.resolve_trait(found),
            })
        };
        if expected.trait_() != found.trait_() || expected.params().len() != found.params().len() {
            return Err(mismatch(self));
        }
        for pair in expected.params().iter().zip_eq(found.params()) {
            match pair {
                (ParameterValue::Type(expected_type), ParameterValue::Type(found_type)) => {
                    self.unify_types(expected_type, found_type)?;
                }
                (ParameterValue::Const(expected_value), ParameterValue::Const(found_value)) => {
                    self.unify_const(expected_value, found_value)?;
                }
                // Lifetimes take no part in type inference.
                (ParameterValue::Region(_), ParameterValue::Region(_)) => {}
                (ParameterValue::Type(_), ParameterValue::Const(_) | ParameterValue::Region(_))
                | (ParameterValue::Const(_), ParameterValue::Type(_) | ParameterValue::Region(_))
                | (ParameterValue::Region(_), ParameterValue::Type(_) | ParameterValue::Const(_)) =>
                {
                    return Err(mismatch(self));
                }
            }
        }
        Ok(())
    }

    fn unify_types(&mut self, expected: &Type, found: &Type) -> Result<(), Box<UnifyError>> {
        let expected = self.shallow_resolve(expected);
        let found = self.shallow_resolve(found);
        if expected == found {
            return Ok(());
        }
        match (type_variable(&expected), type_variable(&found)) {
            (Some(expected_var), Some(found_var)) => {
                self.unify_variables(&expected, expected_var, &found, found_var)
            }
            (Some(var), None) => self.resolve_variable(var, &found, &expected, &found),
            (None, Some(var)) => self.resolve_variable(var, &expected, &expected, &found),
            (None, None) => self.unify_non_primitive(&expected, &found),
        }
    }

    /// Unify two unresolved variables by making one stand for the other.
    fn unify_variables(
        &mut self,
        expected: &Type,
        expected_var: (VarId, VarKind),
        found: &Type,
        found_var: (VarId, VarKind),
    ) -> Result<(), Box<UnifyError>> {
        let expected_stands_for_found = match (expected_var.1, found_var.1) {
            // Which of two variables of a kind stands for the other makes no difference.
            // Keeping the older one is what makes the outcome independent of argument
            // order.
            (VarKind::General, VarKind::General)
            | (VarKind::Integer, VarKind::Integer)
            | (VarKind::Float, VarKind::Float) => expected_var.0 > found_var.0,
            // A literal's variable knows more than a general one -- that the type is
            // numeric -- so it is the one that stays.
            (VarKind::General, VarKind::Integer | VarKind::Float) => true,
            (VarKind::Integer | VarKind::Float, VarKind::General) => false,
            (VarKind::Integer, VarKind::Float) | (VarKind::Float, VarKind::Integer) => {
                return Err(self.mismatch(expected, found));
            }
            // A const variable is not a type.
            (VarKind::Const, _) | (_, VarKind::Const) => {
                return Err(self.mismatch(expected, found));
            }
        };
        if expected_stands_for_found {
            self.union(expected_var, found_var, found.clone());
        } else {
            self.union(found_var, expected_var, expected.clone());
        }
        Ok(())
    }

    /// Resolve the unresolved variable `var` to `type_`, which is not a variable.
    /// `expected` and `found` are the two types being unified, one of which is `var`.
    fn resolve_variable(
        &mut self,
        (var, kind): (VarId, VarKind),
        type_: &Type,
        expected: &Type,
        found: &Type,
    ) -> Result<(), Box<UnifyError>> {
        match kind {
            VarKind::General => {
                if self.occurs_in(var, type_) {
                    let variable = if type_variable(expected).is_some() {
                        expected
                    } else {
                        found
                    };
                    return Err(Box::new(UnifyError::RecursiveType {
                        variable: variable.clone(),
                        type_: self.resolve(type_),
                    }));
                }
            }
            VarKind::Integer => {
                if !type_
                    .as_numeric()
                    .is_some_and(|numeric| numeric.is_known_integer())
                {
                    return Err(self.mismatch(expected, found));
                }
            }
            VarKind::Float => {
                if !type_
                    .as_numeric()
                    .is_some_and(|numeric| numeric.is_known_float())
                {
                    return Err(self.mismatch(expected, found));
                }
            }
            VarKind::Const => return Err(self.mismatch(expected, found)),
        }
        self.bind_type(var, kind, type_.clone());
        Ok(())
    }

    /// Whether `var` occurs in `type_` once everything known is taken into account.
    pub fn occurs_in(&self, var: VarId, type_: &Type) -> bool {
        type_.all_inner_types().any(|inner| {
            let Some((inner_var, _)) = type_variable(inner) else {
                return false;
            };
            if inner_var == var {
                return true;
            }
            let resolved = self.shallow_resolve(inner);
            resolved != *inner && self.occurs_in(var, &resolved)
        })
    }

    /// Unify two types neither of which is a variable.
    fn unify_non_primitive(
        &mut self,
        expected: &Type,
        found: &Type,
    ) -> Result<(), Box<UnifyError>> {
        match (expected, found) {
            (Type::Slice(expected_slice), Type::Slice(found_slice)) => {
                self.unify_types(expected_slice.item(), found_slice.item())
            }
            (Type::Array(expected_array), Type::Array(found_array)) => {
                self.unify_types(expected_array.item(), found_array.item())?;
                self.unify_const(expected_array.length(), found_array.length())
            }
            (Type::Tuple(expected_tuple), Type::Tuple(found_tuple)) => self.unify_type_lists(
                expected_tuple.fields(),
                found_tuple.fields(),
                expected,
                found,
            ),
            (Type::Enum(expected_enum), Type::Enum(found_enum)) => {
                if expected_enum.enum_scope_path() != found_enum.enum_scope_path() {
                    return Err(self.mismatch(expected, found));
                }
                self.unify_value_lists(expected_enum.params(), found_enum.params(), expected, found)
            }
            (Type::Struct(expected_struct), Type::Struct(found_struct)) => {
                if expected_struct.struct_scope_path() != found_struct.struct_scope_path() {
                    return Err(self.mismatch(expected, found));
                }
                self.unify_value_lists(
                    expected_struct.params(),
                    found_struct.params(),
                    expected,
                    found,
                )
            }
            (Type::Union(expected_union), Type::Union(found_union)) => {
                if expected_union.union_scope_path() != found_union.union_scope_path() {
                    return Err(self.mismatch(expected, found));
                }
                self.unify_value_lists(
                    expected_union.params(),
                    found_union.params(),
                    expected,
                    found,
                )
            }
            (Type::Fn(expected_fn), Type::Fn(found_fn)) => {
                if expected_fn.is_unsafe() != found_fn.is_unsafe() {
                    return Err(self.mismatch(expected, found));
                }
                self.unify_type_lists(
                    expected_fn.arguments(),
                    found_fn.arguments(),
                    expected,
                    found,
                )?;
                self.unify_types(expected_fn.return_type(), found_fn.return_type())
            }
            (Type::Ref(expected_ref), Type::Ref(found_ref)) => {
                if expected_ref.is_mutable() != found_ref.is_mutable() {
                    return Err(self.mismatch(expected, found));
                }
                self.unify_types(expected_ref.target(), found_ref.target())
            }
            (Type::Pointer(expected_pointer), Type::Pointer(found_pointer)) => {
                if expected_pointer.is_mutable() != found_pointer.is_mutable() {
                    return Err(self.mismatch(expected, found));
                }
                self.unify_types(expected_pointer.target(), found_pointer.target())
            }
            (Type::Dyn(expected_dyn), Type::Dyn(found_dyn)) => {
                let same_bindings = expected_dyn
                    .bindings()
                    .map(|(key, _)| key)
                    .eq(found_dyn.bindings().map(|(key, _)| key));
                if expected_dyn.trait_().trait_() != found_dyn.trait_().trait_() || !same_bindings {
                    return Err(self.mismatch(expected, found));
                }
                self.unify_value_lists(
                    expected_dyn.trait_().params(),
                    found_dyn.trait_().params(),
                    expected,
                    found,
                )?;
                self.unify_type_lists(
                    expected_dyn.binding_values(),
                    found_dyn.binding_values(),
                    expected,
                    found,
                )
            }
            // A projection that is still a projection here is one nothing more can be
            // said about -- `<T as Iterator>::Item` for a generic `T` -- and is a type of
            // its own, equal to the same projection of the same type. One that could
            // still be worked out is replaced by a variable before it gets here.
            (Type::AssociatedType(expected_projection), Type::AssociatedType(found_projection)) => {
                if expected_projection.ident() != found_projection.ident()
                    || expected_projection.trait_().trait_() != found_projection.trait_().trait_()
                {
                    return Err(self.mismatch(expected, found));
                }
                self.unify_types(
                    expected_projection.self_type(),
                    found_projection.self_type(),
                )?;
                self.unify_value_lists(
                    expected_projection.trait_().params(),
                    found_projection.trait_().params(),
                    expected,
                    found,
                )
            }
            // Everything else has no parts, and two such types that are the same type
            // were equal to begin with.
            _ => Err(self.mismatch(expected, found)),
        }
    }

    /// Unify two lists of types element by element. `expected` and `found` are the types
    /// the lists are parts of: a difference in length is a mismatch between those.
    fn unify_type_lists(
        &mut self,
        expected_items: &[Type],
        found_items: &[Type],
        expected: &Type,
        found: &Type,
    ) -> Result<(), Box<UnifyError>> {
        if expected_items.len() != found_items.len() {
            return Err(self.mismatch(expected, found));
        }
        for (expected_item, found_item) in expected_items.iter().zip_eq(found_items) {
            self.unify_types(expected_item, found_item)?;
        }
        Ok(())
    }

    /// Unify two lists of generic arguments element by element. `expected` and `found`
    /// are the types the lists are parts of.
    fn unify_value_lists(
        &mut self,
        expected_values: &[ParameterValue],
        found_values: &[ParameterValue],
        expected: &Type,
        found: &Type,
    ) -> Result<(), Box<UnifyError>> {
        if expected_values.len() != found_values.len() {
            return Err(self.mismatch(expected, found));
        }
        for pair in expected_values.iter().zip_eq(found_values) {
            match pair {
                (ParameterValue::Type(expected_type), ParameterValue::Type(found_type)) => {
                    self.unify_types(expected_type, found_type)?;
                }
                (ParameterValue::Const(expected_value), ParameterValue::Const(found_value)) => {
                    self.unify_const(expected_value, found_value)?;
                }
                // Lifetimes take no part in type inference.
                (ParameterValue::Region(_), ParameterValue::Region(_)) => {}
                (ParameterValue::Type(_), ParameterValue::Const(_) | ParameterValue::Region(_))
                | (ParameterValue::Const(_), ParameterValue::Type(_) | ParameterValue::Region(_))
                | (ParameterValue::Region(_), ParameterValue::Type(_) | ParameterValue::Const(_)) =>
                {
                    return Err(self.mismatch(expected, found));
                }
            }
        }
        Ok(())
    }

    fn mismatch(&self, expected: &Type, found: &Type) -> Box<UnifyError> {
        Box::new(UnifyError::Mismatch {
            expected: self.resolve(expected),
            found: self.resolve(found),
        })
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::{
            infer::test_utils::{origin, struct_type, tuple},
            type_::{ArrayType, FnType, PointerType, RefType},
        },
    };

    fn array(item: Type, length: ConstParameterValue) -> Type {
        ArrayType::new(item, length).into()
    }

    fn mismatch(expected: Type, found: Type) -> Box<UnifyError> {
        Box::new(UnifyError::Mismatch { expected, found })
    }

    #[test]
    fn variable_takes_the_type_it_is_unified_with() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        table.unify(&a, &Type::U8).unwrap();
        assert_eq!(table.resolve(&a), Type::U8);

        let b = table.fresh_type(origin());
        table.unify(&Type::BOOL, &b).unwrap();
        assert_eq!(table.resolve(&b), Type::BOOL);
    }

    #[test]
    fn unified_variables_are_resolved_together() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        let b = table.fresh_type(origin());
        let c = table.fresh_type(origin());
        table.unify(&a, &b).unwrap();
        table.unify(&c, &b).unwrap();
        table.unify(&a, &a).unwrap();
        // The oldest variable is the one the others stand for.
        assert_eq!(table.resolve(&b), a);
        assert_eq!(table.resolve(&c), a);

        table.unify(&c, &Type::Str).unwrap();
        assert_eq!(table.resolve(&a), Type::Str);
        assert_eq!(table.resolve(&b), Type::Str);
    }

    #[test]
    fn a_resolved_variable_has_to_match() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        table.unify(&a, &Type::U8).unwrap();
        table.unify(&a, &Type::U8).unwrap();
        assert_eq!(
            table.unify(&a, &Type::BOOL),
            Err(mismatch(Type::U8, Type::BOOL))
        );
    }

    #[test]
    fn integer_variable_only_becomes_an_integer_type() {
        let mut table = InferTable::new();
        let int = table.fresh_integer(origin());
        assert_eq!(
            table.unify(&Type::BOOL, &int),
            Err(mismatch(Type::BOOL, int.clone()))
        );
        assert_eq!(
            table.unify(&int, &Type::F64),
            Err(mismatch(int.clone(), Type::F64))
        );
        assert!(table.unify(&int, &Type::CHAR).is_err());
        assert!(table.unify(&int, &struct_type("S", vec![])).is_err());
        assert!(table.unify(&int, &Type::new_ref(Type::U8)).is_err());
        table.unify(&int, &Type::U64).unwrap();
        assert_eq!(table.resolve(&int), Type::U64);
    }

    #[test]
    fn float_variable_only_becomes_a_float_type() {
        let mut table = InferTable::new();
        let float = table.fresh_float(origin());
        assert!(table.unify(&float, &Type::I32).is_err());
        let int = table.fresh_integer(origin());
        assert_eq!(table.unify(&float, &int), Err(mismatch(float.clone(), int)));
        table.unify(&Type::F32, &float).unwrap();
        assert_eq!(table.resolve(&float), Type::F32);
    }

    #[test]
    fn general_variable_unified_with_a_literal_stays_numeric() {
        let mut table = InferTable::new();
        let general = table.fresh_type(origin());
        let int = table.fresh_integer(origin());
        // The general variable is older, and still it is the one that gives way.
        table.unify(&general, &int).unwrap();
        assert_eq!(table.resolve(&general), int);
        assert!(table.unify(&general, &Type::BOOL).is_err());

        table.unify(&general, &Type::I16).unwrap();
        assert_eq!(table.resolve(&int), Type::I16);
        assert_eq!(table.resolve(&general), Type::I16);
    }

    #[test]
    fn integer_variables_unify_with_each_other() {
        let mut table = InferTable::new();
        let a = table.fresh_integer(origin());
        let b = table.fresh_integer(origin());
        table.unify(&b, &a).unwrap();
        table.unify(&b, &Type::USIZE).unwrap();
        assert_eq!(table.resolve(&a), Type::USIZE);
    }

    #[test]
    fn structure_is_unified_part_by_part() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        let b = table.fresh_type(origin());
        let c = table.fresh_type(origin());
        let expected = struct_type(
            "S",
            vec![
                tuple(vec![a.clone(), Type::BOOL]),
                Type::new_ref(Type::new_slice(b.clone())),
                FnType::new(vec![Type::U8, c.clone()], Type::UNIT).into(),
            ],
        );
        let found = struct_type(
            "S",
            vec![
                tuple(vec![Type::U8, Type::BOOL]),
                Type::new_ref(Type::new_slice(Type::CHAR)),
                FnType::new(vec![Type::U8, a.clone()], Type::UNIT).into(),
            ],
        );
        table.unify(&expected, &found).unwrap();
        assert_eq!(table.resolve(&a), Type::U8);
        assert_eq!(table.resolve(&b), Type::CHAR);
        assert_eq!(table.resolve(&c), Type::U8);
        assert_eq!(table.resolve(&expected), table.resolve(&found));
    }

    #[test]
    fn mismatch_reports_the_innermost_pair() {
        let mut table = InferTable::new();
        let expected = tuple(vec![Type::U8, Type::new_ref(Type::BOOL)]);
        let found = tuple(vec![Type::U8, Type::new_ref(Type::CHAR)]);
        assert_eq!(
            table.unify(&expected, &found),
            Err(mismatch(Type::BOOL, Type::CHAR))
        );
    }

    #[test]
    fn different_shapes_do_not_unify() {
        let mut table = InferTable::new();
        let pair = tuple(vec![Type::U8, Type::U8]);
        let triple = tuple(vec![Type::U8, Type::U8, Type::U8]);
        assert_eq!(
            table.unify(&pair, &triple),
            Err(mismatch(pair.clone(), triple))
        );

        let shared = Type::new_ref(Type::U8);
        let exclusive = Type::new_ref_mut(Type::U8);
        assert_eq!(
            table.unify(&shared, &exclusive),
            Err(mismatch(shared.clone(), exclusive))
        );

        let const_pointer: Type = PointerType::new(Type::U8, false).into();
        let mut_pointer: Type = PointerType::new(Type::U8, true).into();
        assert!(table.unify(&const_pointer, &mut_pointer).is_err());
        let reference: Type = RefType::new(Type::U8, false).into();
        assert!(table.unify(&const_pointer, &reference).is_err());

        assert!(
            table
                .unify(&struct_type("S", vec![]), &struct_type("T", vec![]))
                .is_err()
        );
        assert!(
            table
                .unify(&struct_type("S", vec![Type::U8]), &struct_type("S", vec![]))
                .is_err()
        );

        let unary: Type = FnType::new(vec![Type::U8], Type::UNIT).into();
        let binary: Type = FnType::new(vec![Type::U8, Type::U8], Type::UNIT).into();
        assert!(table.unify(&unary, &binary).is_err());
        let returning: Type = FnType::new(vec![Type::U8], Type::BOOL).into();
        assert_eq!(
            table.unify(&unary, &returning),
            Err(mismatch(Type::UNIT, Type::BOOL))
        );
    }

    #[test]
    fn never_is_only_equal_to_itself() {
        let mut table = InferTable::new();
        table.unify(&Type::Never, &Type::Never).unwrap();
        assert!(table.unify(&Type::Never, &Type::U8).is_err());
        assert!(table.unify(&Type::UNIT, &Type::Never).is_err());
    }

    #[test]
    fn array_length_is_inferred() {
        let mut table = InferTable::new();
        let length = table.fresh_const(origin());
        let item = table.fresh_type(origin());
        let expected = array(item.clone(), length.clone());
        let found = array(Type::U8, ConstParameterValue::from_usize(3));
        table.unify(&expected, &found).unwrap();
        assert_eq!(table.resolve(&expected), found);
        assert_eq!(
            table.shallow_resolve_const(&length),
            ConstParameterValue::from_usize(3)
        );
    }

    #[test]
    fn const_variables_unify_with_each_other() {
        let mut table = InferTable::new();
        let a = table.fresh_const(origin());
        let b = table.fresh_const(origin());
        table.unify_const(&b, &a).unwrap();
        assert_eq!(table.shallow_resolve_const(&b), a);
        table
            .unify_const(&b, &ConstParameterValue::Bool(true))
            .unwrap();
        assert_eq!(
            table.shallow_resolve_const(&a),
            ConstParameterValue::Bool(true)
        );
    }

    #[test]
    fn different_array_lengths_do_not_unify() {
        let mut table = InferTable::new();
        let two = ConstParameterValue::from_usize(2);
        let three = ConstParameterValue::from_usize(3);
        assert_eq!(
            table.unify(
                &array(Type::U8, two.clone()),
                &array(Type::U8, three.clone())
            ),
            Err(Box::new(UnifyError::ConstMismatch {
                expected: two,
                found: three
            }))
        );
    }

    #[test]
    fn a_variable_cannot_contain_itself() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        let cyclic = Type::new_ref(a.clone());
        assert_eq!(
            table.unify(&a, &cyclic),
            Err(Box::new(UnifyError::RecursiveType {
                variable: a.clone(),
                type_: cyclic.clone()
            }))
        );
        assert_eq!(table.resolve(&a), a);

        // The cycle can also go through a variable that is already resolved.
        let b = table.fresh_type(origin());
        table.unify(&b, &tuple(vec![a.clone(), Type::U8])).unwrap();
        let through_b = Type::new_slice(b.clone());
        assert_eq!(
            table.unify(&through_b, &a),
            Err(Box::new(UnifyError::RecursiveType {
                variable: a.clone(),
                type_: Type::new_slice(tuple(vec![a.clone(), Type::U8]))
            }))
        );
    }

    #[test]
    fn failed_unification_leaves_the_table_untouched() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        let b = table.fresh_type(origin());
        let expected = tuple(vec![a.clone(), b.clone(), Type::U8]);
        let found = tuple(vec![Type::CHAR, Type::BOOL, Type::U16]);
        assert_eq!(
            table.unify(&expected, &found),
            Err(mismatch(Type::U8, Type::U16))
        );
        assert_eq!(table.resolve(&a), a);
        assert_eq!(table.resolve(&b), b);
        assert_eq!(table.unresolved_vars().count(), 2);
    }

    #[test]
    fn traits_unify_by_their_arguments() {
        use crate::infer::test_utils::{trait_, trait_item};

        let from = trait_item("From", &["T"]);
        let into = trait_item("Into", &["T"]);
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        table
            .unify_trait(
                &trait_(&from, vec![tuple(vec![a.clone(), Type::BOOL])]),
                &trait_(&from, vec![tuple(vec![Type::U8, Type::BOOL])]),
            )
            .unwrap();
        assert_eq!(table.resolve(&a), Type::U8);

        assert_eq!(
            table.unify_trait(
                &trait_(&from, vec![a.clone()]),
                &trait_(&from, vec![Type::CHAR])
            ),
            Err(mismatch(Type::U8, Type::CHAR))
        );
        // Another trait is another trait, whatever its arguments.
        let b = table.fresh_type(origin());
        let expected = trait_(&from, vec![b.clone()]);
        let found = trait_(&into, vec![Type::U8]);
        assert_eq!(
            table.unify_trait(&expected, &found),
            Err(Box::new(UnifyError::TraitMismatch {
                expected: expected.clone(),
                found: found.clone()
            }))
        );
        assert_eq!(table.resolve(&b), b);
    }

    #[test]
    fn mismatch_shows_what_was_known_at_the_time() {
        let mut table = InferTable::new();
        let a = table.fresh_type(origin());
        let expected = tuple(vec![a.clone(), Type::new_slice(a.clone())]);
        let found = tuple(vec![Type::U8, Type::new_slice(Type::BOOL)]);
        assert_eq!(
            table.unify(&expected, &found),
            Err(mismatch(Type::U8, Type::BOOL))
        );
    }
}
