use {
    crate::{
        Result,
        definitions::{Parameter, TraitInstance},
        infer::{BoundPredicate, Predicate, TraitPredicate},
        type_::Type,
    },
    std::sync::Arc,
    syn::Ident,
};

/// Identifies an `impl` to the [`Oracle`] that listed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImplId(pub usize);

/// What a trait `impl` says before its items: `impl<params> trait_ for self_type where
/// bounds`. Everything is written in terms of `params`.
#[derive(Debug, Clone)]
pub struct ImplHeader {
    pub id: ImplId,
    pub params: Vec<Parameter>,
    pub self_type: Type,
    pub trait_: TraitInstance,
    pub bounds: Vec<BoundPredicate>,
}

/// An implementation of a trait that the language provides and no `impl` block states: a
/// function pointer implements `Fn`, a tuple of `Copy` types is `Copy`.
#[derive(Debug, Clone)]
pub struct BuiltinImpl {
    /// The trait, with the arguments it is implemented for. For `fn(u8) -> bool` asked
    /// about any of the `Fn` traits, the argument is `(u8,)`, whatever the argument in the
    /// question was.
    pub trait_: TraitInstance,
    /// What has to hold for the implementation to apply.
    pub nested: Vec<Predicate>,
    /// The associated types the implementation defines.
    pub bindings: Vec<(Ident, Type)>,
}

/// What the language itself says about a trait predicate.
#[derive(Debug, Clone)]
pub enum BuiltinAnswer {
    /// Nothing: the `impl`s decide.
    NotBuiltin,
    /// It holds through this implementation, if the arguments of the trait agree with it.
    Holds(BuiltinImpl),
    /// It does not hold, and no `impl` can make it.
    Refuted,
    /// It cannot be told yet.
    Ambiguous,
}

/// What trait selection needs to know about the program: everything that is not in the
/// inference table.
///
/// The types in a question can contain inference variables. They are resolved as far as
/// the table knows them, and the self type of a trait predicate is never itself a variable
/// that could be any type.
pub trait Oracle {
    /// The predicates that hold by assumption where the code being checked is: the bounds
    /// of the items it is in, together with what follows from them.
    fn env(&self) -> &[Predicate];

    /// What the language itself says about `goal`.
    fn builtin(&self, goal: &TraitPredicate) -> Result<BuiltinAnswer>;

    /// The `impl`s of the trait of `goal` that are not ruled out by the shape of its self
    /// type. This is a pre-selection: whether one of them applies is for the caller to
    /// find out.
    fn impls(&self, goal: &TraitPredicate) -> Result<Vec<Arc<ImplHeader>>>;

    /// The associated type `ident` as the `impl` defines it, in terms of the parameters of
    /// the `impl`. `None` if the `impl` does not define it.
    fn impl_associated_type(&self, impl_: ImplId, ident: &Ident) -> Result<Option<Type>>;
}
