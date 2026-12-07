//! Matching outside of a body: what the parameters of an `impl` have to stand for to make
//! it the `impl` for a type, whether one type is an instance of another.
//!
//! A [`Matcher`] solves for a set of placeholders -- generic parameters, or the inference
//! variables of a type that is the more general one -- by unifying in a table of its own
//! that is thrown away afterwards. Whatever else is in the types it is shown is left
//! alone: [`Matcher::matches`] only succeeds when the solution makes the pattern equal to
//! the other type as that type is.

use {
    super::table::{InferTable, type_variable},
    crate::{
        definitions::{ConstParameterValue, ParamMapping, Parameter, ParameterValue},
        infer::{VarOrigin, substitute},
        type_::{Region, Type},
        type_check::UnknownFactory,
    },
};

/// The first id of the variables a matcher allocates. The variables of a body are counted
/// from one, so the two never meet, and a variable that stands for a placeholder is newer
/// than any variable in the types the matcher is shown: unifying the two keeps the other.
const FIRST_VAR_ID: u64 = 1 << 62;

fn is_placeholder_var(type_: &Type) -> bool {
    type_variable(type_).is_some_and(|(var, _)| var.id() >= FIRST_VAR_ID)
}

fn is_placeholder_const(value: &ConstParameterValue) -> bool {
    match value {
        ConstParameterValue::Unknown(unknown) => unknown.id() >= FIRST_VAR_ID,
        _ => false,
    }
}

fn mentions_placeholder_var(value: &ParameterValue) -> bool {
    match value {
        ParameterValue::Type(type_) => {
            type_.all_inner_types().any(is_placeholder_var)
                || type_.all_inner_const_params().any(is_placeholder_const)
        }
        ParameterValue::Const(value) => is_placeholder_const(value),
        ParameterValue::Region(_) => false,
    }
}

pub struct Matcher {
    table: InferTable,
    /// The variable that stands for each placeholder.
    vars: ParamMapping,
}

impl Matcher {
    fn new() -> Self {
        Self {
            table: InferTable::with_factory(UnknownFactory::starting_at(FIRST_VAR_ID)),
            vars: ParamMapping::new(),
        }
    }

    /// A matcher that solves for `params`.
    pub fn for_params(params: &[Parameter]) -> Self {
        let mut matcher = Self::new();
        for param in params {
            let value = match param {
                // Nothing is solved for a lifetime, which stands for no particular one in
                // what the solution is applied to.
                Parameter::Lifetime(_) => ParameterValue::region(Region::Erased),
                Parameter::Type(_) => {
                    ParameterValue::Type(matcher.table.fresh_type(VarOrigin::Unspecified))
                }
                Parameter::Const(_) => {
                    ParameterValue::Const(matcher.table.fresh_const(VarOrigin::Unspecified))
                }
            };
            matcher.vars.insert_param_mapping(param.clone(), value);
        }
        matcher
    }

    /// A matcher that solves for the inference variables in `values`.
    pub fn for_variables_of<'a>(values: impl IntoIterator<Item = &'a ParameterValue>) -> Self {
        let mut matcher = Self::new();
        for value in values {
            match value {
                ParameterValue::Type(type_) => matcher.add_variables_of(type_),
                ParameterValue::Const(value) => matcher.add_const_variable(value),
                ParameterValue::Region(_) => {}
            }
        }
        matcher
    }

    /// Solve for values with the lifetimes they have in what is matched against. They are
    /// dropped otherwise, as inference does: this is for matching against a type the
    /// source wrote.
    pub fn keeping_regions(mut self) -> Self {
        self.table.keep_regions();
        self
    }

    fn add_variables_of(&mut self, type_: &Type) {
        for inner in type_.all_inner_types() {
            if self.vars.types().contains_key(inner) {
                continue;
            }
            let var = match inner {
                Type::Unknown(_) => self.table.fresh_type(VarOrigin::Unspecified),
                Type::Numeric(numeric) => {
                    if numeric.is_unknown_integer() {
                        self.table.fresh_integer(VarOrigin::Unspecified)
                    } else if numeric.is_unknown_float() {
                        self.table.fresh_float(VarOrigin::Unspecified)
                    } else {
                        continue;
                    }
                }
                _ => continue,
            };
            self.vars.insert_type_mapping(inner.clone(), var);
        }
        for value in type_.all_inner_const_params() {
            self.add_const_variable(value);
        }
    }

    fn add_const_variable(&mut self, value: &ConstParameterValue) {
        if value.is_unknown() && !self.vars.consts().contains_key(value) {
            let var = self.table.fresh_const(VarOrigin::Unspecified);
            self.vars.insert_const_mapping(value.clone(), var);
        }
    }

    /// `type_` with the variable of each placeholder in its place.
    pub fn open(&self, type_: &Type) -> Type {
        substitute(&self.vars, type_)
    }

    /// [`Self::open`] for a generic argument.
    pub fn open_value(&self, value: &ParameterValue) -> ParameterValue {
        match value {
            ParameterValue::Type(type_) => ParameterValue::Type(self.open(type_)),
            ParameterValue::Const(value) => {
                ParameterValue::Const(value.substitute_params(&self.vars))
            }
            ParameterValue::Region(region) => {
                ParameterValue::region(self.vars.substitute_region(region.region()))
            }
        }
    }

    /// `type_` with what is known so far about the variables in it.
    pub fn resolve(&self, type_: &Type) -> Type {
        self.table.resolve(type_)
    }

    /// Make the two types the same, whatever in them that takes. Returns whether they can
    /// be.
    pub fn unify(&mut self, first: &Type, second: &Type) -> bool {
        self.table.unify(first, second).is_ok()
    }

    /// [`Self::unify`] for two generic arguments.
    pub fn unify_value(&mut self, first: &ParameterValue, second: &ParameterValue) -> bool {
        match (first, second) {
            (ParameterValue::Type(first), ParameterValue::Type(second)) => {
                self.unify(first, second)
            }
            (ParameterValue::Const(first), ParameterValue::Const(second)) => {
                self.table.unify_const(first, second).is_ok()
            }
            // Lifetimes take no part in matching.
            (ParameterValue::Region(_), ParameterValue::Region(_)) => true,
            (ParameterValue::Type(_), ParameterValue::Const(_) | ParameterValue::Region(_))
            | (ParameterValue::Const(_), ParameterValue::Type(_) | ParameterValue::Region(_))
            | (ParameterValue::Region(_), ParameterValue::Type(_) | ParameterValue::Const(_)) => {
                false
            }
        }
    }

    /// Make `pattern`, which was [opened](Self::open), the same as `fixed`, without saying
    /// anything about what is in `fixed`. Returns whether that can be done.
    pub fn matches(&mut self, pattern: &Type, fixed: &Type) -> bool {
        self.matches_value(
            &ParameterValue::Type(pattern.clone()),
            &ParameterValue::Type(fixed.clone()),
        )
    }

    /// [`Self::matches`] for two generic arguments.
    pub fn matches_value(&mut self, pattern: &ParameterValue, fixed: &ParameterValue) -> bool {
        let snapshot = self.table.snapshot();
        if self.unify_value(pattern, fixed) && self.table.resolve_value(fixed) == *fixed {
            self.table.commit(snapshot);
            true
        } else {
            self.table.rollback_to(snapshot);
            false
        }
    }

    /// What each placeholder stands for as far as that is known: a placeholder nothing is
    /// known about is its variable.
    pub fn partial_solution(&self) -> ParamMapping {
        let mut solution = ParamMapping::new();
        for (placeholder, var) in self.vars.types() {
            solution.insert_type_mapping(placeholder.clone(), self.table.resolve(var));
        }
        for (placeholder, var) in self.vars.consts() {
            solution
                .insert_const_mapping(placeholder.clone(), self.table.shallow_resolve_const(var));
        }
        for (placeholder, region) in self.vars.regions() {
            solution.insert_region_mapping(placeholder.clone(), region.clone());
        }
        solution
    }

    /// Whether what was matched so far leaves every placeholder open that `value`, which
    /// is written in terms of the placeholders, mentions.
    pub fn is_open(&self, value: &Type) -> bool {
        mentions_placeholder_var(&ParameterValue::Type(self.resolve(&self.open(value))))
    }

    /// Whether nothing is left open.
    pub fn is_solved(&self) -> bool {
        let partial = self.partial_solution();
        !partial
            .types()
            .values()
            .any(|value| mentions_placeholder_var(&ParameterValue::Type(value.clone())))
            && !partial.consts().values().any(is_placeholder_const)
    }

    /// What each placeholder stands for. A placeholder that nothing is known about is not
    /// in the solution, and one that is only known to be the same as another one stands
    /// for that one.
    pub fn solution(&self) -> ParamMapping {
        let partial = self.partial_solution();
        // The first placeholder that an open variable stands for gives the variable its
        // name.
        let mut names = ParamMapping::new();
        for (placeholder, value) in partial.types() {
            if is_placeholder_var(value) && !names.types().contains_key(value) {
                names.insert_type_mapping(value.clone(), placeholder.clone());
            }
        }
        for (placeholder, value) in partial.consts() {
            if is_placeholder_const(value) && !names.consts().contains_key(value) {
                names.insert_const_mapping(value.clone(), placeholder.clone());
            }
        }
        let mut solution = ParamMapping::new();
        for (placeholder, value) in partial.types() {
            let value = substitute(&names, value);
            if value != *placeholder {
                solution.insert_type_mapping(placeholder.clone(), value);
            }
        }
        for (placeholder, value) in partial.consts() {
            let value = value.substitute_params(&names);
            if value != *placeholder {
                solution.insert_const_mapping(placeholder.clone(), value);
            }
        }
        for (placeholder, region) in partial.regions() {
            solution.insert_region_mapping(placeholder.clone(), region.clone());
        }
        solution
    }
}

/// Whether `specific` is `general` with something in place of each inference variable of
/// `general`: `Vec<u8>` is an instance of `Vec<_>`, and so is `Vec<_>` itself.
pub fn is_instance(general: &ParameterValue, specific: &ParameterValue) -> bool {
    are_instances([(general, specific)])
}

/// [`is_instance`] for several pairs at once: an inference variable that occurs in more
/// than one of the general values stands for the same thing in each.
pub fn are_instances<'a>(
    pairs: impl IntoIterator<Item = (&'a ParameterValue, &'a ParameterValue)> + Clone,
) -> bool {
    let mut matcher = Matcher::for_variables_of(pairs.clone().into_iter().map(|pair| pair.0));
    pairs
        .into_iter()
        .all(|(general, specific)| matcher.matches_value(&matcher.open_value(general), specific))
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::infer::test_utils::{param, struct_type, tuple},
    };

    fn unknown(factory: &mut UnknownFactory) -> Type {
        factory.create_unknown_type().into()
    }

    fn value(type_: &Type) -> ParameterValue {
        ParameterValue::Type(type_.clone())
    }

    #[test]
    fn solves_for_params() {
        let (t_param, t) = param("T");
        let (u_param, u) = param("U");
        let mut matcher = Matcher::for_params(&[t_param, u_param]);
        let pattern = matcher.open(&tuple(vec![t.clone(), struct_type("S", vec![t.clone()])]));
        let fixed = tuple(vec![Type::U8, struct_type("S", vec![Type::U8])]);
        assert!(matcher.matches(&pattern, &fixed));
        assert!(!matcher.is_solved());
        assert!(matcher.is_open(&u));
        assert!(!matcher.is_open(&t));
        let solution = matcher.solution();
        assert_eq!(solution.types().get(&t), Some(&Type::U8));
        assert_eq!(solution.types().get(&u), None);
    }

    #[test]
    fn rejects_conflicting_uses_of_a_param() {
        let (t_param, t) = param("T");
        let mut matcher = Matcher::for_params(&[t_param]);
        let pattern = matcher.open(&tuple(vec![t.clone(), t]));
        assert!(!matcher.matches(&pattern, &tuple(vec![Type::U8, Type::BOOL])));
    }

    #[test]
    fn leaves_the_fixed_side_alone() {
        let mut factory = UnknownFactory::new();
        let variable = unknown(&mut factory);
        let other = unknown(&mut factory);
        let (t_param, t) = param("T");

        // A parameter can stand for a variable of the other side.
        let mut matcher = Matcher::for_params(std::slice::from_ref(&t_param));
        let pattern = matcher.open(&struct_type("S", vec![t.clone()]));
        assert!(matcher.matches(&pattern, &struct_type("S", vec![variable.clone()])));
        assert_eq!(matcher.solution().types().get(&t), Some(&variable));

        // A variable of the other side cannot be made to stand for something.
        let mut matcher = Matcher::for_params(&[]);
        assert!(!matcher.matches(&Type::U8, &variable));
        let mut matcher = Matcher::for_params(&[t_param]);
        let pattern = matcher.open(&tuple(vec![t.clone(), t]));
        assert!(!matcher.matches(&pattern, &tuple(vec![variable, other])));
    }

    #[test]
    fn params_that_stand_for_one_another() {
        let (t_param, t) = param("T");
        let (u_param, u) = param("U");
        let mut matcher = Matcher::for_params(&[t_param, u_param]);
        let first = matcher.open(&t);
        let second = matcher.open(&u);
        assert!(matcher.unify(&first, &second));
        let solution = matcher.solution();
        assert_eq!(solution.types().get(&t), None);
        assert_eq!(solution.types().get(&u), Some(&t));
    }

    #[test]
    fn instances() {
        let mut factory = UnknownFactory::new();
        let variable = unknown(&mut factory);
        let general = struct_type("S", vec![variable.clone()]);
        let specific = struct_type("S", vec![Type::U8]);
        assert!(is_instance(&value(&general), &value(&specific)));
        assert!(is_instance(&value(&general), &value(&general)));
        assert!(!is_instance(&value(&specific), &value(&general)));
        assert!(!is_instance(
            &value(&general),
            &value(&struct_type("R", vec![Type::U8]))
        ));

        let pair = tuple(vec![variable.clone(), variable.clone()]);
        assert!(is_instance(
            &value(&pair),
            &value(&tuple(vec![Type::U8, Type::U8]))
        ));
        assert!(!is_instance(
            &value(&pair),
            &value(&tuple(vec![Type::U8, Type::BOOL]))
        ));
        assert!(are_instances([
            (&value(&variable), &value(&Type::U8)),
            (&value(&general), &value(&specific)),
        ]));
        assert!(!are_instances([
            (&value(&variable), &value(&Type::BOOL)),
            (&value(&general), &value(&specific)),
        ]));
    }
}
