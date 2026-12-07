//! Lifetime elision: giving a lifetime to each place in the types of an item that leaves
//! one out.
//!
//! In a function signature, every lifetime that an argument leaves out is one of its own.
//! One that the return type leaves out is the lifetime of the `&Self` the receiver is
//! declared with, if there is one, and otherwise the one lifetime the arguments mention, if
//! they mention exactly one. If neither decides it, leaving it out is an error. In the type
//! of a `const` or a `static`, a lifetime that is left out is `'static`.
//!
//! Lifetimes are counted as they are written, each one left out being one of its own: the
//! `&` of a reference, a `'_`, and every lifetime parameter of a type or trait that is
//! named without lifetime arguments. `Self` and a type alias count for what they are
//! written with, not for what is behind them. So the rules are applied while the types are
//! parsed: an [`Elision`] goes along with the parser, which asks it for each lifetime that
//! is left out and tells it of each one that is named.
//!
//! A lifetime inside a function pointer, or in the parenthesized arguments of an `Fn`
//! trait, belongs to that type and not to the item: the parser leaves the [`Elision`]
//! behind there.
//!
//! Where there is nothing to take a lifetime from, as in the type of a field, leaving it
//! out is an error: see [`has_elided_lifetime`].

use crate::{
    infer::TypeMap,
    type_::{Region, Type},
};

#[derive(Debug)]
enum Rule {
    /// The arguments of a function: every lifetime left out is one of its own.
    Arguments,
    /// The return type of a function: a lifetime left out is the one the arguments decide.
    Returned(Option<Region>),
    /// The type of a `const` or a `static`.
    Static,
    /// The header of an `impl`: a lifetime can be left out where one is written, as in `&T`
    /// and `Wrapper<'_>`, but not along with all the lifetime arguments of a path.
    ImplHeader,
}

/// The elision rules for the types of one item, with what the types parsed so far say.
///
/// It is handed to the parser only for the types the item itself writes: see
/// [`TypeParseContext`](crate::type_::TypeParseContext).
#[derive(Debug)]
pub struct Elision {
    rule: Rule,
    /// The lifetimes the arguments write by name, each once.
    named: Vec<Region>,
    /// How many lifetimes the arguments leave out.
    count: u32,
    /// Whether the type being parsed is the one a receiver is declared with.
    is_receiver: bool,
    /// The lifetime of the `&Self` that the receiver is declared with.
    self_reference: Option<Region>,
    /// Whether the return type leaves out a lifetime that nothing decides.
    is_required_lifetime_missing: bool,
}

impl Elision {
    fn new(rule: Rule) -> Self {
        Self {
            rule,
            named: Vec::new(),
            count: 0,
            is_receiver: false,
            self_reference: None,
            is_required_lifetime_missing: false,
        }
    }

    /// The rules for the signature of a function. The arguments come first: see
    /// [`Self::start_return_type`].
    pub fn for_signature() -> Self {
        Self::new(Rule::Arguments)
    }

    /// The rules for the type of a `const` or a `static`.
    pub fn for_static() -> Self {
        Self::new(Rule::Static)
    }

    /// The rules for the type and the trait in the header of an `impl`.
    pub fn for_impl_header() -> Self {
        Self::new(Rule::ImplHeader)
    }

    /// The lifetime that stands for one that a path leaves out along with all the other
    /// lifetime arguments of what it names, as `Wrapper` does for `Wrapper<'a>`.
    pub fn omitted(&mut self) -> Region {
        if matches!(self.rule, Rule::ImplHeader) {
            self.is_required_lifetime_missing = true;
        }
        self.elided()
    }

    /// The lifetime that stands where one is left out.
    pub fn elided(&mut self) -> Region {
        match &self.rule {
            Rule::Arguments => {
                let region = Region::Anon(self.count);
                self.count += 1;
                region
            }
            Rule::Returned(Some(region)) => region.clone(),
            Rule::Returned(None) => {
                self.is_required_lifetime_missing = true;
                Region::Erased
            }
            Rule::Static => Region::Static,
            // The lifetimes of a header are not told apart.
            Rule::ImplHeader => Region::Erased,
        }
    }

    /// Take note of a lifetime that is written by name.
    pub fn note_named(&mut self, region: &Region) {
        if matches!(self.rule, Rule::Arguments) && !self.named.contains(region) {
            self.named.push(region.clone());
        }
    }

    /// Take note of the lifetime of a reference to a type that is written `Self`.
    pub fn note_self_reference(&mut self, region: &Region) {
        if self.is_receiver && self.self_reference.is_none() {
            self.self_reference = Some(region.clone());
        }
    }

    /// Say whether the types parsed from now on are what a receiver is declared with.
    pub fn set_receiver(&mut self, is_receiver: bool) {
        self.is_receiver = is_receiver;
    }

    /// Go on from the arguments of a signature to its return type.
    pub fn start_return_type(&mut self) {
        let output = match &self.self_reference {
            Some(region) => Some(region.clone()),
            None => match (self.named.as_slice(), self.count) {
                ([], 1) => Some(Region::Anon(0)),
                ([region], 0) => Some(region.clone()),
                _ => None,
            },
        };
        self.rule = Rule::Returned(output);
    }

    /// The lifetime that the arguments decide for the return type, once that is started.
    pub fn output(&self) -> Option<Region> {
        match &self.rule {
            Rule::Returned(output) => output.clone(),
            Rule::Arguments | Rule::Static | Rule::ImplHeader => None,
        }
    }

    /// Whether a lifetime is left out where it cannot be: in a return type where nothing
    /// decides it, or in a path in the header of an `impl`.
    pub fn is_required_lifetime_missing(&self) -> bool {
        self.is_required_lifetime_missing
    }

    /// How many lifetimes the arguments leave out.
    pub fn count(&self) -> u32 {
        self.count
    }
}

/// Give a lifetime to what is still erased in the types of a signature that were parsed
/// under `elision`: one that came with a type that is written somewhere else, as with an
/// argument of type `Self` in `impl Wrapper<'_>`. In an argument it is one of its own, and
/// in the return type it is the lifetime the arguments decide.
///
/// What cannot be decided stays erased, which asks nothing of a caller.
pub fn name_remaining_lifetimes(
    arguments: Vec<Type>,
    return_type: Type,
    elision: &Elision,
) -> (Vec<Type>, Type) {
    let first = elision.count();
    let mut name = Replace::new(|index| Region::Anon(first + index));
    let arguments = arguments
        .iter()
        .map(|argument| name.map_type(argument))
        .collect();
    let return_type = match elision.output() {
        Some(region) => Replace::new(|_| region.clone()).map_type(&return_type),
        None => return_type,
    };
    (arguments, return_type)
}

/// Whether `type_` has a reference that does not say its lifetime, leaving aside what is
/// inside a function pointer or a trait object.
pub fn has_elided_lifetime(type_: &Type) -> bool {
    let mut count = Replace::new(|_| Region::Erased);
    count.map_type(type_);
    count.count > 0
}

/// Goes through the lifetimes of a type that belong to a signature -- of its references, and
/// the lifetime arguments of its structs, enums and unions -- replacing each erased one.
struct Replace<F> {
    /// The region for the erased one at this position, counting from zero.
    replacement: F,
    count: u32,
}

impl<F: FnMut(u32) -> Region> Replace<F> {
    fn new(replacement: F) -> Self {
        Self {
            replacement,
            count: 0,
        }
    }
}

impl<F: FnMut(u32) -> Region> TypeMap for Replace<F> {
    fn map_type(&mut self, type_: &Type) -> Type {
        match type_ {
            // Their lifetimes are their own.
            Type::Fn(_) | Type::Dyn(_) => type_.clone(),
            _ => self.map_parts(type_),
        }
    }

    fn map_region(&mut self, region: &Region) -> Region {
        match region {
            Region::Erased => {
                let index = self.count;
                self.count += 1;
                (self.replacement)(index)
            }
            region => region.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::type_::{FnType, RefType},
    };

    fn reference(region: Region, target: Type) -> Type {
        RefType::new(target, false).with_region(region).into()
    }

    fn region_of(type_: &Type) -> Region {
        match type_ {
            Type::Ref(reference) => reference.region().clone(),
            other => panic!("`{other}` is not a reference"),
        }
    }

    #[test]
    fn every_elided_argument_lifetime_is_its_own() {
        let mut elision = Elision::for_signature();
        assert_eq!(elision.elided(), Region::Anon(0));
        assert_eq!(elision.elided(), Region::Anon(1));
        assert_eq!(elision.count(), 2);
    }

    #[test]
    fn return_type_takes_the_only_argument_lifetime() {
        let mut elision = Elision::for_signature();
        elision.elided();
        elision.start_return_type();
        assert_eq!(elision.elided(), Region::Anon(0));
        assert!(!elision.is_required_lifetime_missing());

        // The only one, even if it is written twice.
        let mut elision = Elision::for_signature();
        elision.note_named(&Region::Static);
        elision.note_named(&Region::Static);
        elision.start_return_type();
        assert_eq!(elision.elided(), Region::Static);
    }

    #[test]
    fn return_type_takes_the_lifetime_of_the_receiver() {
        let mut elision = Elision::for_signature();
        elision.set_receiver(true);
        let receiver = elision.elided();
        elision.note_self_reference(&receiver);
        elision.set_receiver(false);
        // A reference to `Self` in another argument is not the receiver.
        let other = elision.elided();
        elision.note_self_reference(&other);
        elision.start_return_type();
        assert_eq!(elision.elided(), receiver);
    }

    #[test]
    fn lifetime_is_missing_when_arguments_do_not_decide() {
        // Two lifetimes and no receiver.
        let mut elision = Elision::for_signature();
        elision.elided();
        elision.note_named(&Region::Static);
        elision.start_return_type();
        assert!(!elision.is_required_lifetime_missing());
        assert_eq!(elision.elided(), Region::Erased);
        assert!(elision.is_required_lifetime_missing());

        // No lifetime at all.
        let mut elision = Elision::for_signature();
        elision.start_return_type();
        assert_eq!(elision.elided(), Region::Erased);
        assert!(elision.is_required_lifetime_missing());
    }

    #[test]
    fn lifetime_left_out_in_a_static_is_static() {
        let mut elision = Elision::for_static();
        assert_eq!(elision.elided(), Region::Static);
    }

    #[test]
    fn remaining_lifetimes_are_named_after_the_written_ones() {
        let mut elision = Elision::for_signature();
        let written = reference(elision.elided(), Type::U8);
        let callback: Type =
            FnType::new(vec![reference(Region::Erased, Type::U8)], Type::UNIT).into();
        let arguments = vec![written, reference(Region::Erased, Type::U8), callback];
        elision.start_return_type();
        let (arguments, return_type) =
            name_remaining_lifetimes(arguments, reference(Region::Erased, Type::U8), &elision);
        assert_eq!(region_of(&arguments[0]), Region::Anon(0));
        assert_eq!(region_of(&arguments[1]), Region::Anon(1));
        // The lifetimes of a function pointer are not the signature's.
        let Type::Fn(callback) = &arguments[2] else {
            unreachable!()
        };
        assert_eq!(region_of(&callback.arguments()[0]), Region::Erased);
        assert_eq!(region_of(&return_type), Region::Anon(0));
    }
}
