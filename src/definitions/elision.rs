//! Lifetime elision: adding explicit lifetimes to a function signature that omits them.
//!
//! Every unspecified lifetime in an argument is separate. Unspecified lifetime in the
//! return type becomes the lifetime of `&self` or `&mut self` if the function has such a receiver,
//! and otherwise the one lifetime the arguments mention, if they mention exactly one.
//!
//! A lifetime inside a function pointer or a trait object belongs to that type, not to the
//! signature, and is left as it is.
//!
//! Where there is nothing to take a lifetime from -- the type of a field, or a return type
//! the arguments do not decide -- leaving it out is an error.

use crate::{
    infer::TypeMap,
    type_::{RefType, Region, Type},
};

/// A signature with the elision rules applied.
pub struct Elided {
    pub arguments: Vec<Type>,
    pub return_type: Type,
    /// The return type leaves out a lifetime that the references among the arguments do not
    /// decide: there is none, or more than one and no `&self`.
    ///
    /// Whether that is an error depends on what else the arguments are. A lifetime can also
    /// come from one that is not a reference, such as `Ref<'_, T>`, and the lifetimes of
    /// such types are not kept.
    pub is_return_type_undecided: bool,
}

/// Apply the elision rules to the argument types and the return type of a signature.
///
/// What cannot be decided stays erased, which asks nothing of a caller.
pub fn elide_lifetimes(arguments: Vec<Type>, return_type: Type, has_receiver: bool) -> Elided {
    let mut name = Replace::new(Region::Anon);
    let arguments: Vec<Type> = arguments
        .iter()
        .map(|argument| name.map_type(argument))
        .collect();

    let receiver = match arguments.first() {
        Some(Type::Ref(receiver)) if has_receiver => Some(receiver.region().clone()),
        _ => None,
    };
    let output = receiver.or_else(|| {
        let mut mentioned = Vec::new();
        for argument in &arguments {
            Replace::new(|_| Region::Erased)
                .visiting(|region| {
                    if !mentioned.contains(region) {
                        mentioned.push(region.clone());
                    }
                })
                .map_type(argument);
        }
        match mentioned.as_slice() {
            [region] => Some(region.clone()),
            _ => None,
        }
    });
    let mut elided_in_return_type = 0;
    let return_type = match &output {
        Some(region) => Replace::new(|_| region.clone()).map_type(&return_type),
        None => {
            let mut count = Replace::new(|_| Region::Erased);
            count.map_type(&return_type);
            elided_in_return_type = count.count;
            return_type
        }
    };
    Elided {
        arguments,
        return_type,
        is_return_type_undecided: elided_in_return_type > 0,
    }
}

/// Whether `type_` has a reference that does not say its lifetime, leaving aside what is
/// inside a function pointer or a trait object.
pub fn has_elided_lifetime(type_: &Type) -> bool {
    let mut count = Replace::new(|_| Region::Erased);
    count.map_type(type_);
    count.count > 0
}

/// Goes through the references of a type that belong to a signature, replacing each erased
/// region.
struct Replace<F, V> {
    /// The region for the erased one at this position, counting from zero.
    replacement: F,
    /// Called with every region that was there already.
    visit: V,
    count: u32,
}

impl<F: FnMut(u32) -> Region> Replace<F, fn(&Region)> {
    fn new(replacement: F) -> Self {
        Self {
            replacement,
            visit: |_| {},
            count: 0,
        }
    }

    fn visiting<V: FnMut(&Region)>(self, visit: V) -> Replace<F, V> {
        Replace {
            replacement: self.replacement,
            visit,
            count: self.count,
        }
    }
}

impl<F: FnMut(u32) -> Region, V: FnMut(&Region)> TypeMap for Replace<F, V> {
    fn map_type(&mut self, type_: &Type) -> Type {
        match type_ {
            Type::Ref(reference) => {
                let region = match reference.region() {
                    Region::Erased => {
                        let index = self.count;
                        self.count += 1;
                        (self.replacement)(index)
                    }
                    region => {
                        (self.visit)(region);
                        region.clone()
                    }
                };
                RefType::new(self.map_type(reference.target()), reference.is_mutable())
                    .with_region(region)
                    .into()
            }
            // Their lifetimes are their own.
            Type::Fn(_) | Type::Dyn(_) => type_.clone(),
            _ => self.map_parts(type_),
        }
    }
}

#[cfg(test)]
mod tests {
    use {super::*, crate::type_::FnType};

    fn reference(region: Region, target: Type) -> Type {
        RefType::new(target, false).with_region(region).into()
    }

    fn erased(target: Type) -> Type {
        reference(Region::Erased, target)
    }

    fn region_of(type_: &Type) -> Region {
        match type_ {
            Type::Ref(reference) => reference.region().clone(),
            other => panic!("`{other}` is not a reference"),
        }
    }

    #[test]
    fn every_elided_argument_lifetime_is_its_own() {
        let nested = erased(erased(Type::U8));
        let Elided { arguments, .. } =
            elide_lifetimes(vec![nested, erased(Type::U8)], Type::UNIT, false);
        assert_eq!(region_of(&arguments[0]), Region::Anon(0));
        let Type::Ref(outer) = &arguments[0] else {
            unreachable!()
        };
        assert_eq!(region_of(outer.target()), Region::Anon(1));
        assert_eq!(region_of(&arguments[1]), Region::Anon(2));
    }

    #[test]
    fn written_lifetimes_are_kept() {
        let Elided {
            arguments,
            return_type,
            is_return_type_undecided,
        } = elide_lifetimes(
            vec![reference(Region::Static, Type::U8)],
            reference(Region::Static, Type::U8),
            false,
        );
        assert!(!is_return_type_undecided);
        assert_eq!(region_of(&arguments[0]), Region::Static);
        assert_eq!(region_of(&return_type), Region::Static);
    }

    #[test]
    fn return_type_takes_the_only_argument_lifetime() {
        let Elided { return_type, .. } =
            elide_lifetimes(vec![erased(Type::U8), Type::U8], erased(Type::U8), false);
        assert_eq!(region_of(&return_type), Region::Anon(0));

        // The only one, even if it is written twice.
        let static_ = reference(Region::Static, Type::U8);
        let Elided { return_type, .. } =
            elide_lifetimes(vec![static_.clone(), static_], erased(Type::U8), false);
        assert_eq!(region_of(&return_type), Region::Static);
    }

    #[test]
    fn return_type_takes_the_receiver_lifetime() {
        let Elided { return_type, .. } = elide_lifetimes(
            vec![erased(Type::U8), erased(Type::U8)],
            erased(Type::U8),
            true,
        );
        assert_eq!(region_of(&return_type), Region::Anon(0));
    }

    #[test]
    fn return_type_stays_erased_when_arguments_do_not_decide() {
        // Two lifetimes and no receiver.
        let Elided { return_type, .. } = elide_lifetimes(
            vec![erased(Type::U8), erased(Type::U8)],
            erased(Type::U8),
            false,
        );
        assert_eq!(region_of(&return_type), Region::Erased);

        // No lifetime at all.
        let Elided { return_type, .. } = elide_lifetimes(vec![Type::U8], erased(Type::U8), false);
        assert_eq!(region_of(&return_type), Region::Erased);

        // A receiver taken by value does not decide either.
        let Elided { return_type, .. } = elide_lifetimes(
            vec![Type::U8, erased(Type::U8), erased(Type::U8)],
            erased(Type::U8),
            true,
        );
        assert_eq!(region_of(&return_type), Region::Erased);
    }

    #[test]
    fn says_when_the_return_type_is_left_undecided() {
        let undecided = |arguments, return_type, has_receiver| {
            elide_lifetimes(arguments, return_type, has_receiver).is_return_type_undecided
        };
        assert!(undecided(vec![], erased(Type::U8), false));
        assert!(undecided(
            vec![erased(Type::U8), erased(Type::U8)],
            erased(Type::U8),
            false
        ));
        assert!(!undecided(vec![erased(Type::U8)], erased(Type::U8), false));
        assert!(!undecided(
            vec![erased(Type::U8), erased(Type::U8)],
            erased(Type::U8),
            true
        ));
        // Nothing is left out.
        assert!(!undecided(vec![], Type::U8, false));
        assert!(!undecided(
            vec![],
            reference(Region::Static, Type::U8),
            false
        ));
    }

    #[test]
    fn lifetimes_of_a_function_pointer_are_not_the_signature_s() {
        let callback: Type = FnType::new(vec![erased(Type::U8)], Type::UNIT).into();
        let Elided {
            arguments,
            return_type,
            ..
        } = elide_lifetimes(vec![callback, erased(Type::U8)], erased(Type::U8), false);
        let Type::Fn(callback) = &arguments[0] else {
            unreachable!()
        };
        assert_eq!(region_of(&callback.arguments()[0]), Region::Erased);
        assert_eq!(region_of(&arguments[1]), Region::Anon(0));
        assert_eq!(region_of(&return_type), Region::Anon(0));
    }
}
