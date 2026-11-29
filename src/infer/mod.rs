//! Type inference state that does not depend on what is being checked: inference
//! variables, what they stand for, unification, and trait obligations.
//!
//! An inference variable is a type or a const value that is not known yet. Inside a
//! [`Type`](crate::type_::Type) it is written as `Type::Unknown`, as
//! `NumericType::UnknownInteger` or `NumericType::UnknownFloat` for the type of an unsuffixed
//! literal, or as `ConstParameterValue::Unknown` for a const value. What a variable turned
//! out to be is recorded in the [`InferTable`] and nowhere else: a type that mentions a
//! variable is never rewritten when the variable is resolved, it is
//! [resolved](InferTable::resolve) when someone needs to look at it.
//!
//! There are no lifetimes in a `Type`, so there is no subtyping, and unification is plain
//! equality. Everything directional -- a `&mut T` passed where a `&T` is expected, `!` used
//! where any type is expected -- is a coercion and is decided by the checker before it
//! unifies.
//!
//! What cannot be said by unifying two types is said by an [`Obligation`]: a type
//! implements a trait, an associated type is some type. Obligations wait in a
//! [`FulfillmentContext`] until the types in them are known well enough for
//! [selection](SelectionContext) to find the one implementation there is, which in turn can
//! resolve variables: the `impl` says what the arguments of its trait and its associated
//! types are. What the program contains -- its `impl`s, the bounds that hold where the
//! code is -- is behind the [`Oracle`] trait, and the loaded packages are one
//! implementation of it, [`PackagesOracle`].
//!
//! `Type::Infer` and `ConstParameterValue::Infer` are not variables. They mean that the
//! source said `_` and nobody allocated a variable for it. To the table they are opaque,
//! equal only to themselves, so whoever builds the types has to allocate a variable for
//! every `_` instead.

// Nothing outside the unit tests uses this module until the single-pass checker is built
// on top of it.
#![allow(dead_code, unused_imports)]

mod fold;
mod fulfill;
mod normalize;
mod oracle;
mod origin;
mod packages_oracle;
mod predicate;
mod resolve;
mod select;
mod table;
mod unify;

pub use self::{
    fold::{substitute, substitute_projection, substitute_trait},
    fulfill::{FulfillmentContext, FulfillmentError, FulfillmentErrorKind},
    normalize::Normalized,
    oracle::{BuiltinAnswer, BuiltinImpl, ImplHeader, ImplId, Oracle},
    origin::{ObligationCause, VarOrigin},
    packages_oracle::{PackagesOracle, match_trait_impl, trait_impl_header},
    predicate::{
        BoundPredicate, Obligation, Predicate, ProjectionPredicate, TraitPredicate,
        bound_predicates,
    },
    resolve::Unresolved,
    select::{
        CandidateSource, Confirmation, DEPTH_LIMIT, ImplMatch, Projected, Selection,
        SelectionContext, mentions_params,
    },
    table::{InferTable, Snapshot, VarId, VarKind},
    unify::UnifyError,
};

#[cfg(test)]
mod test_utils {
    use {
        crate::{
            PackageId, Result, ScopePath,
            definitions::{Parameter, ParameterValue, TraitInstance, TraitItem, TraitPath},
            infer::{
                BoundPredicate, BuiltinAnswer, ImplHeader, ImplId, ObligationCause, Oracle,
                Predicate, ProjectionPredicate, TraitPredicate, VarOrigin,
            },
            scope_path::ScopePathComponent,
            scoped::AssociatedItems,
            type_::{StructType, Type, TypeKey, TypeParameter, UnresolvedAssociatedType},
        },
        proc_macro2::Span,
        std::{cell::Cell, sync::Arc},
        syn::Ident,
    };

    pub fn origin() -> VarOrigin {
        VarOrigin::Expression {
            span: Span::call_site(),
        }
    }

    pub fn cause() -> ObligationCause {
        ObligationCause::Expression {
            span: Span::call_site(),
        }
    }

    fn ident(name: &str) -> Ident {
        Ident::new(name, Span::call_site())
    }

    fn package_root() -> ScopePath {
        ScopePath::new_package_root(PackageId::new("test".into(), "test".into()))
    }

    /// A struct type called `name`, declared at the root of a test package.
    pub fn struct_type(name: &str, params: Vec<Type>) -> Type {
        let path = package_root().join(ScopePathComponent::Type(ident(name)));
        StructType::new(path, params.into_iter().map(ParameterValue::Type).collect()).into()
    }

    pub fn tuple(fields: Vec<Type>) -> Type {
        crate::type_::TupleType::new(fields).into()
    }

    /// A generic type parameter called `name`, as a parameter and as the type that names
    /// it.
    pub fn param(name: &str) -> (Parameter, Type) {
        let param = TypeParameter::new(package_root(), ident(name), None);
        (Parameter::Type(param.clone()), Type::Parameter(param))
    }

    /// A trait called `name`, declared at the root of a test package, with the type
    /// parameters `params` besides `Self`. Each call makes a trait of its own.
    pub fn trait_item(name: &str, params: &[&str]) -> TraitItem {
        let params = ["Self"]
            .iter()
            .chain(params)
            .map(|name| param(name).0)
            .collect();
        let syn_item =
            syn::parse_str(&format!("trait {name} {{}}")).expect("failed to parse a trait");
        TraitItem::new(
            TraitPath {
                parent_scope_path: package_root(),
                ident: ident(name),
            },
            params,
            syn_item,
            AssociatedItems::default(),
        )
    }

    pub fn trait_(item: &TraitItem, args: Vec<Type>) -> TraitInstance {
        TraitInstance::new(
            item.clone(),
            args.into_iter().map(ParameterValue::Type).collect(),
        )
    }

    /// The predicate `self_type: item<args>`.
    pub fn implements(self_type: Type, item: &TraitItem, args: Vec<Type>) -> Predicate {
        Predicate::Trait(TraitPredicate {
            self_type,
            trait_: trait_(item, args),
        })
    }

    /// The type `<self_type as item<args>>::name`.
    pub fn projection(
        self_type: Type,
        item: &TraitItem,
        args: Vec<Type>,
        name: &str,
    ) -> UnresolvedAssociatedType {
        UnresolvedAssociatedType::new(self_type, trait_(item, args), ident(name))
    }

    /// The predicate `projection == value`.
    pub fn equates(projection: UnresolvedAssociatedType, value: Type) -> Predicate {
        Predicate::Projection(ProjectionPredicate { projection, value })
    }

    type Builtin = Box<dyn Fn(&TraitPredicate) -> BuiltinAnswer>;

    /// An `impl` and the associated types it defines.
    type FakeImpl = (Arc<ImplHeader>, Vec<(Ident, Type)>);

    /// A program made of trait `impl`s and nothing else.
    #[derive(Default)]
    pub struct FakeOracle {
        pub env: Vec<Predicate>,
        impls: Vec<FakeImpl>,
        builtin: Option<Builtin>,
        /// How many times the `impl`s of a trait were asked for.
        pub impl_queries: Cell<usize>,
    }

    impl FakeOracle {
        /// Add `impl<params> trait_ for self_type where bounds { type name = type; ... }`.
        pub fn add_impl(
            &mut self,
            params: Vec<Parameter>,
            self_type: Type,
            trait_: TraitInstance,
            bounds: Vec<Predicate>,
            types: Vec<(&str, Type)>,
        ) -> ImplId {
            let id = ImplId(self.impls.len());
            let header = ImplHeader {
                id,
                params,
                self_type,
                trait_,
                bounds: bounds
                    .into_iter()
                    .map(|predicate| BoundPredicate {
                        predicate,
                        span: Span::call_site(),
                    })
                    .collect(),
            };
            let types = types
                .into_iter()
                .map(|(name, type_)| (ident(name), type_))
                .collect();
            self.impls.push((Arc::new(header), types));
            id
        }

        pub fn set_builtin(
            &mut self,
            builtin: impl Fn(&TraitPredicate) -> BuiltinAnswer + 'static,
        ) {
            self.builtin = Some(Box::new(builtin));
        }
    }

    impl Oracle for FakeOracle {
        fn env(&self) -> &[Predicate] {
            &self.env
        }

        fn builtin(&self, goal: &TraitPredicate) -> Result<BuiltinAnswer> {
            Ok(match &self.builtin {
                Some(builtin) => builtin(goal),
                None => BuiltinAnswer::NotBuiltin,
            })
        }

        fn impls(&self, goal: &TraitPredicate) -> Result<Vec<Arc<ImplHeader>>> {
            self.impl_queries.set(self.impl_queries.get() + 1);
            let key = TypeKey::of(&goal.self_type);
            Ok(self
                .impls
                .iter()
                .map(|(header, _)| header)
                .filter(|header| {
                    header.trait_.trait_() == goal.trait_.trait_()
                        && TypeKey::of(&header.self_type).may_unify(&key)
                })
                .cloned()
                .collect())
        }

        fn impl_associated_type(&self, impl_: ImplId, ident: &Ident) -> Result<Option<Type>> {
            Ok(self.impls[impl_.0]
                .1
                .iter()
                .find(|(name, _)| name == ident)
                .map(|(_, type_)| type_.clone()))
        }
    }
}
