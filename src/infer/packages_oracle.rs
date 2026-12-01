use {
    crate::{
        Context, Result, ScopePath,
        definitions::{Knowns, ParameterValue, TraitImpl, TraitInstance, dyn_trait_impls},
        error::ErrorLevel,
        infer::{
            BuiltinAnswer, BuiltinImpl, ImplHeader, ImplId, ImplMatch, InferTable, ObligationCause,
            Oracle, Predicate, TraitPredicate, bound_predicates, substitute,
        },
        packages::Definitions,
        type_::{ClosureType, FnType, StructType, TupleType, Type},
        well_known::WELL_KNOWN,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    std::{cell::RefCell, sync::Arc},
    syn::Ident,
};

/// What `trait_impl` says before its items, with its bounds as predicates.
pub fn trait_impl_header(
    definitions: Definitions<'_>,
    id: ImplId,
    trait_impl: &TraitImpl,
    error_level: ErrorLevel,
) -> Result<ImplHeader> {
    let bounds = match trait_impl.impl_scope_path() {
        // An impl does not inherit what is known where it is written.
        Some(scope_path) => {
            bound_predicates(&definitions.scope_bounds(scope_path, &Knowns::EMPTY, error_level)?)
        }
        None => Vec::new(),
    };
    Ok(ImplHeader {
        id,
        params: trait_impl.params().to_vec(),
        self_type: trait_impl.self_type().clone(),
        trait_: trait_impl.trait_instance().clone(),
        bounds,
    })
}

/// Whether `trait_impl` can be the implementation `goal` asks for, going by its trait and
/// its self type and leaving its bounds aside.
///
/// When it can, the inference variables in `goal` are resolved as far as the impl
/// determines them. When it cannot, `table` is left as it was.
pub fn match_trait_impl(
    table: &mut InferTable,
    trait_impl: &TraitImpl,
    goal: &TraitPredicate,
    cause: &ObligationCause,
) -> Option<ImplMatch> {
    let header = ImplHeader {
        id: ImplId(0),
        params: trait_impl.params().to_vec(),
        self_type: trait_impl.self_type().clone(),
        trait_: trait_impl.trait_instance().clone(),
        bounds: Vec::new(),
    };
    let snapshot = table.snapshot();
    match table.match_impl(&header, goal, cause, 0) {
        Ok(matched) => {
            table.commit(snapshot);
            Some(matched)
        }
        Err(_) => {
            table.rollback_to(snapshot);
            None
        }
    }
}

/// The loaded packages, as trait selection sees them from one place in the code.
pub struct PackagesOracle<'a> {
    definitions: Definitions<'a>,
    /// What is known to hold at that place.
    knowns: &'a Knowns,
    env: Vec<Predicate>,
    error_level: ErrorLevel,
    /// The impls that were listed as candidates. The index of an impl is its [`ImplId`].
    impls: RefCell<IndexMap<TraitImpl, Arc<ImplHeader>>>,
    /// The closures of the body that is being checked, with the types of their parameters
    /// and of what they return.
    closures: RefCell<IndexMap<ScopePath, (Vec<Type>, Type)>>,
}

impl<'a> PackagesOracle<'a> {
    /// `knowns` is what holds by assumption: the bounds of the items around the code, and
    /// what follows from them.
    pub fn new(definitions: Definitions<'a>, knowns: &'a Knowns, error_level: ErrorLevel) -> Self {
        Self {
            definitions,
            knowns,
            // The header of the `impl` the code is in is among the bounds as well. It holds
            // through that `impl`, which is found like any other.
            env: bound_predicates(knowns.as_bounds())
                .into_iter()
                .map(|bound| bound.predicate)
                .filter(|predicate| match predicate {
                    Predicate::Trait(predicate) => {
                        knowns.assumes(&predicate.self_type, &predicate.trait_)
                    }
                    Predicate::Projection(_) => true,
                })
                .collect(),
            error_level,
            impls: RefCell::new(IndexMap::new()),
            closures: RefCell::new(IndexMap::new()),
        }
    }

    /// Say what the closure at `scope_path`, which is in the body that is being checked,
    /// is called with and what it returns. The types can mention inference variables of
    /// that body.
    pub fn register_closure(&self, scope_path: ScopePath, arguments: Vec<Type>, return_type: Type) {
        self.closures
            .borrow_mut()
            .insert(scope_path, (arguments, return_type));
    }

    /// The impl that was listed as a candidate under `id`.
    pub fn trait_impl(&self, id: ImplId) -> Result<TraitImpl> {
        self.impls
            .borrow()
            .get_index(id.0)
            .map(|(trait_impl, _)| trait_impl.clone())
            .context(self.error_level, "unknown impl id")
    }

    fn header(&self, trait_impl: &TraitImpl) -> Result<Arc<ImplHeader>> {
        if let Some(header) = self.impls.borrow().get(trait_impl) {
            return Ok(header.clone());
        }
        let id = ImplId(self.impls.borrow().len());
        let header = Arc::new(trait_impl_header(
            self.definitions,
            id,
            trait_impl,
            self.error_level,
        )?);
        self.impls
            .borrow_mut()
            .insert(trait_impl.clone(), header.clone());
        Ok(header)
    }

    /// The implementation of an `Fn` trait by something that is called with `arguments`
    /// and returns `return_type`.
    fn callable(goal: &TraitPredicate, arguments: Vec<Type>, return_type: Type) -> BuiltinImpl {
        let trait_item = goal.trait_.trait_();
        // `Output` is declared by `FnOnce`, and the other two inherit it.
        let bindings = if trait_item.trait_path() == &WELL_KNOWN.traits.fn_once {
            vec![(Ident::new("Output", Span::call_site()), return_type)]
        } else {
            Vec::new()
        };
        BuiltinImpl {
            trait_: TraitInstance::new(
                trait_item.clone(),
                vec![ParameterValue::Type(TupleType::new(arguments).into())],
            ),
            nested: Vec::new(),
            bindings,
        }
    }

    fn callable_from_fn_pointer(goal: &TraitPredicate, fn_: &FnType) -> BuiltinAnswer {
        BuiltinAnswer::Holds(Self::callable(
            goal,
            fn_.arguments().to_vec(),
            fn_.return_type().clone(),
        ))
    }

    /// The implementation of an `Fn` trait by a closure of a body that has been analysed.
    fn callable_from_closure(
        &self,
        goal: &TraitPredicate,
        closure: &StructType,
    ) -> Result<BuiltinAnswer> {
        let trait_path = goal.trait_.trait_().trait_path();
        let resolved_closures = self
            .definitions
            .package_caches(closure.owner_package())?
            .resolved_closures
            .lock();
        let resolved = resolved_closures
            .get(&ClosureType::new(closure.struct_scope_path().clone()))
            .context(self.error_level, "unresolved closure type")?;
        let function = if trait_path == &WELL_KNOWN.traits.fn_ {
            resolved.fn_.as_ref()
        } else if trait_path == &WELL_KNOWN.traits.fn_mut {
            resolved.fn_mut.as_ref()
        } else {
            Some(&resolved.fn_once)
        };
        // A closure that moves out of what it captures can only be called once.
        let Some(function) = function else {
            return Ok(BuiltinAnswer::Refuted);
        };
        // The registry holds the closure in terms of the parameters of the item it is
        // written in.
        let mapping = resolved
            .struct_definition
            .params()
            .create_mapping(closure.params())?;
        let fn_type = function.fn_type();
        // The first argument is the closure itself.
        let arguments = fn_type
            .arguments()
            .iter()
            .skip(1)
            .map(|argument| substitute(&mapping, argument))
            .collect();
        let return_type = substitute(&mapping, fn_type.return_type());
        Ok(BuiltinAnswer::Holds(Self::callable(
            goal,
            arguments,
            return_type,
        )))
    }
}

impl PackagesOracle<'_> {
    /// Whether `type_: Sized` is among the bounds that hold by assumption.
    fn is_assumed_sized(&self, type_: &Type) -> bool {
        self.env.iter().any(|predicate| match predicate {
            Predicate::Trait(predicate) => {
                &predicate.self_type == type_
                    && predicate.trait_.trait_().trait_path() == &WELL_KNOWN.traits.sized
            }
            Predicate::Projection(_) => false,
        })
    }
}

impl Oracle for PackagesOracle<'_> {
    fn env(&self) -> &[Predicate] {
        &self.env
    }

    fn builtin(&self, goal: &TraitPredicate) -> Result<BuiltinAnswer> {
        let traits = &WELL_KNOWN.traits;
        let trait_path = goal.trait_.trait_().trait_path();
        let self_type = &goal.self_type;
        let holds = || {
            BuiltinAnswer::Holds(BuiltinImpl {
                trait_: goal.trait_.clone(),
                nested: Vec::new(),
                bindings: Vec::new(),
            })
        };

        // The sizedness traits are implemented by the compiler: `core` declares them and
        // has no impl for any of them. The two below hold for every type there is.
        if trait_path == &traits.pointee_sized || trait_path == &traits.meta_sized {
            return Ok(holds());
        }
        if trait_path == &traits.sized {
            if self_type.is_unsized() {
                return Ok(BuiltinAnswer::Refuted);
            }
            return Ok(holds());
        }
        if trait_path == &traits.destruct {
            return Ok(holds());
        }
        // Every type is `Pointee`, and the compiler knows the metadata of each. Here that
        // knowledge is written as impls, one of them for every `Sized` type. A generic
        // parameter that is not known to be `Sized` is still `Pointee`, but which metadata
        // it has depends on what it is instantiated with, so nothing is said about it.
        if trait_path == &traits.pointee
            && matches!(self_type, Type::Parameter(_) | Type::AssociatedType(_))
            && !self.is_assumed_sized(self_type)
        {
            return Ok(holds());
        }
        // Only a function pointer is `FnPtr`. Deciding this here is what keeps `core`'s
        // `impl<F: FnPtr> PartialEq for F` away from every other type.
        if trait_path == &traits.fn_ptr {
            if self_type.as_fn().is_some() {
                return Ok(holds());
            }
            return Ok(BuiltinAnswer::Refuted);
        }

        // A trait object implements its own trait and the supertraits of it, with the
        // associated types it was written with. Anything else it implements, such as
        // `impl Debug for dyn Error`, is an impl like any other.
        if let Type::Dyn(dyn_) = self_type {
            let implemented =
                dyn_trait_impls(dyn_, self.definitions, self.knowns, self.error_level)?;
            let same_trait = |trait_: &&TraitInstance| trait_.trait_() == goal.trait_.trait_();
            let found = implemented
                .iter()
                .find(|trait_| **trait_ == goal.trait_)
                .or_else(|| implemented.iter().find(same_trait));
            if let Some(trait_) = found {
                let bindings = dyn_
                    .bindings()
                    .filter(|(key, _)| key.trait_path() == trait_path)
                    .map(|(key, value)| (key.ident().clone(), value.clone()))
                    .collect();
                return Ok(BuiltinAnswer::Holds(BuiltinImpl {
                    trait_: trait_.clone(),
                    nested: Vec::new(),
                    bindings,
                }));
            }
        }

        if let Type::Tuple(tuple) = self_type {
            // `core` has no impl of these for tuples: a tuple has them when each of its
            // fields does.
            if trait_path == &traits.copy || trait_path == &traits.clone {
                return Ok(BuiltinAnswer::Holds(BuiltinImpl {
                    trait_: goal.trait_.clone(),
                    nested: tuple
                        .fields()
                        .iter()
                        .map(|field| {
                            Predicate::Trait(TraitPredicate {
                                self_type: field.clone(),
                                trait_: goal.trait_.clone(),
                            })
                        })
                        .collect(),
                    bindings: Vec::new(),
                }));
            }
            if trait_path == &traits.tuple {
                return Ok(holds());
            }
        }

        if traits.all_fn_traits.contains(trait_path) {
            match self_type {
                Type::Fn(fn_) => return Ok(Self::callable_from_fn_pointer(goal, fn_)),
                Type::Struct(struct_) => {
                    if struct_.is_closure() {
                        return self.callable_from_closure(goal, struct_);
                    }
                }
                // A closure of the body that is being checked. Which of these traits it
                // implements depends on what it captures, which is not known before the
                // whole body is checked. It is taken to implement them all: the bound is
                // verified when the call that requires it is written into the tree.
                Type::Closure(closure) => {
                    let closures = self.closures.borrow();
                    let Some((arguments, return_type)) = closures.get(closure.closure_scope_path())
                    else {
                        return Ok(BuiltinAnswer::Ambiguous);
                    };
                    return Ok(BuiltinAnswer::Holds(Self::callable(
                        goal,
                        arguments.clone(),
                        return_type.clone(),
                    )));
                }
                _ => {}
            }
        }

        Ok(BuiltinAnswer::NotBuiltin)
    }

    fn impls(&self, goal: &TraitPredicate) -> Result<Vec<Arc<ImplHeader>>> {
        self.definitions
            .candidate_trait_impls(goal)?
            .into_iter()
            .map(|trait_impl| self.header(trait_impl))
            .collect()
    }

    fn impl_associated_type(&self, impl_: ImplId, ident: &Ident) -> Result<Option<Type>> {
        let resolved = self
            .trait_impl(impl_)?
            .resolved(self.definitions, self.error_level)?;
        let Ok(item) = resolved.item(ident) else {
            return Ok(None);
        };
        Ok(item.as_type().and_then(|item| item.type_()).cloned())
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::{
            ALLOC_PACKAGE_ID, CORE_PACKAGE_ID, Interpreter, PackageConfig, PackageId, ScopePath,
            execution::StackConfig,
            infer::{
                FulfillmentContext, FulfillmentError, FulfillmentErrorKind, Obligation,
                ProjectionPredicate, SelectionContext, VarOrigin,
            },
            path_resolver::{PathContext, ResolutionContext},
            scope_path::ScopePathComponent,
            type_::{UnresolvedAssociatedType, syn_type_to_type},
        },
        std::thread,
    };

    const SOURCE: &str = "
        use alloc::{string::String, vec::Vec};
        struct S;
        struct Wrap<T>(T);
        trait Tr<T> {}
        impl Tr<u8> for S {}
        trait Named { type Name; }
        impl<T> Named for Wrap<T> { type Name = (T, bool); }
        fn generic<T: Iterator<Item = u8> + Clone, U: Iterator>() {}
        fn main() {}
    ";

    fn cause() -> ObligationCause {
        ObligationCause::Expression {
            span: Span::call_site(),
        }
    }

    /// A body in the root of a package made of [`SOURCE`], or in a function of it.
    struct Body<'a> {
        definitions: Definitions<'a>,
        scope_path: ScopePath,
        knowns: &'a Knowns,
        table: InferTable,
        fulfillment: FulfillmentContext,
    }

    impl Body<'_> {
        fn type_(&mut self, source: &str) -> Type {
            let type_ = syn_type_to_type(
                self.definitions,
                &self.scope_path,
                &syn::parse_str(source).unwrap(),
                PathContext::Regular,
                self.knowns,
                Some(self.table.factory()),
                ErrorLevel::Detailed,
            )
            .unwrap();
            self.table.adopt(
                &type_,
                &VarOrigin::Placeholder {
                    span: Span::call_site(),
                },
            );
            type_
        }

        fn trait_(&mut self, source: &str, self_type: &Type) -> TraitInstance {
            ResolutionContext {
                definitions: self.definitions,
                scope_path: &self.scope_path,
                knowns: self.knowns,
                error_level: ErrorLevel::Detailed,
            }
            .resolve_path_as_trait(
                &syn::parse_str(source).unwrap(),
                self_type,
                PathContext::Regular,
                Some(self.table.factory()),
            )
            .unwrap()
        }

        /// Require `self_type: trait_`, both given as source. Returns the trait, for a
        /// look at what its arguments were inferred to be.
        fn require(&mut self, self_type: &str, trait_: &str) -> TraitInstance {
            let self_type = self.type_(self_type);
            let trait_ = self.trait_(trait_, &self_type);
            self.fulfillment.register(Obligation::new(
                TraitPredicate {
                    self_type,
                    trait_: trait_.clone(),
                },
                cause(),
                0,
            ));
            trait_
        }

        /// A variable for the type `<self_type as trait_>::name`.
        fn associated_type(&mut self, self_type: &str, trait_: &str, name: &str) -> Type {
            let self_type = self.type_(self_type);
            let trait_ = self.trait_(trait_, &self_type);
            let value = self.table.fresh_type(VarOrigin::Expression {
                span: Span::call_site(),
            });
            self.fulfillment.register(Obligation::new(
                ProjectionPredicate {
                    projection: UnresolvedAssociatedType::new(
                        self_type,
                        trait_,
                        Ident::new(name, Span::call_site()),
                    ),
                    value: value.clone(),
                },
                cause(),
                0,
            ));
            value
        }

        fn process(&mut self) -> Vec<FulfillmentError> {
            let oracle = PackagesOracle::new(self.definitions, self.knowns, ErrorLevel::Detailed);
            self.fulfillment
                .process(&mut SelectionContext::new(&mut self.table, &oracle))
                .unwrap()
        }

        /// Process the obligations and expect all of them to hold.
        #[track_caller]
        fn holds(&mut self) {
            let errors = self.process();
            assert!(errors.is_empty(), "{errors:#?}");
            let pending: Vec<_> = self.fulfillment.pending().collect();
            assert!(pending.is_empty(), "{pending:#?}");
        }

        /// Process the obligations and expect exactly one of them to fail, being
        /// `predicate` when printed.
        #[track_caller]
        fn fails(&mut self, predicate: &str) {
            let errors = self.process();
            let [error] = &errors[..] else {
                panic!("{errors:#?}");
            };
            assert!(
                matches!(error.kind, FulfillmentErrorKind::Unsatisfied),
                "{error:#?}"
            );
            assert_eq!(error.obligation.predicate.to_string(), predicate);
            assert_eq!(self.fulfillment.pending().count(), 0);
        }

        #[track_caller]
        fn assert_type(&mut self, type_: &Type, expected: &str) {
            let expected = self.type_(expected);
            assert_eq!(self.table.resolve(type_), expected);
        }
    }

    fn check(interpreter: &Interpreter, package_id: &PackageId) {
        let view = interpreter.0.view(package_id).unwrap();
        let definitions = interpreter.0.definitions(&view, StackConfig::default());
        let root = ScopePath::new_package_root(package_id.clone());
        let body = |scope_path: &ScopePath, knowns| Body {
            definitions,
            scope_path: scope_path.clone(),
            knowns,
            table: InferTable::new(),
            fulfillment: FulfillmentContext::new(),
        };
        let no_knowns = Knowns::empty();

        // Impls of the package and of `core`, with and without bounds.
        let mut b = body(&root, &no_knowns);
        b.require("u8", "Copy");
        b.require("String", "Clone");
        b.require("Vec<Option<String>>", "Clone");
        b.require("&[u8]", "IntoIterator");
        b.holds();
        b.require("String", "Copy");
        b.fails("alloc::string::String: core::marker::Copy");
        b.require("Vec<Option<S>>", "Clone");
        b.fails("crate::S: core::clone::Clone");

        // The only impl decides the argument of the trait.
        let mut b = body(&root, &no_knowns);
        let tr = b.require("S", "Tr<_>");
        b.holds();
        let arg = tr.params()[0].as_type().unwrap().clone();
        b.assert_type(&arg, "u8");
        let goal = TraitPredicate {
            self_type: b.type_("S"),
            trait_: b.trait_("Tr<_>", &Type::UNIT),
        };
        let candidates = definitions.candidate_trait_impls(&goal).unwrap();
        let [candidate] = &candidates[..] else {
            panic!("{candidates:#?}");
        };
        assert!(match_trait_impl(&mut b.table, candidate, &goal, &cause()).is_some());
        let arg = goal.trait_.params()[0].as_type().unwrap().clone();
        b.assert_type(&arg, "u8");
        let other = TraitPredicate {
            self_type: b.type_("S"),
            trait_: b.trait_("Tr<bool>", &Type::UNIT),
        };
        assert!(match_trait_impl(&mut b.table, candidate, &other, &cause()).is_none());

        // What the language implements.
        let mut b = body(&root, &no_knowns);
        b.require("(u8, String)", "Clone");
        b.require("&str", "Sized");
        let callable = b.require("fn(u8, char) -> bool", "Fn<_>");
        let output = b.associated_type("fn(u8) -> bool", "FnOnce<(u8,)>", "Output");
        b.holds();
        let args = callable.params()[0].as_type().unwrap().clone();
        b.assert_type(&args, "(u8, char)");
        b.assert_type(&output, "bool");
        b.require("(u8, S)", "Clone");
        b.fails("crate::S: core::clone::Clone");
        b.require("[u8]", "Sized");
        b.fails("[u8]: core::marker::Sized");

        // Associated types, through impls that define them in terms of other ones.
        let mut b = body(&root, &no_knowns);
        let item = b.associated_type("Vec<(u8, bool)>", "IntoIterator", "Item");
        let name = b.associated_type("Wrap<char>", "Named", "Name");
        let nested = b.associated_type(
            "core::iter::Enumerate<core::option::IntoIter<S>>",
            "Iterator",
            "Item",
        );
        let unknown_self = b.type_("_");
        let later = b.table.fresh_type(VarOrigin::Expression {
            span: Span::call_site(),
        });
        let into_iterator = b.trait_("IntoIterator", &unknown_self);
        b.fulfillment.register(Obligation::new(
            ProjectionPredicate {
                projection: UnresolvedAssociatedType::new(
                    unknown_self.clone(),
                    into_iterator,
                    Ident::new("Item", Span::call_site()),
                ),
                value: later.clone(),
            },
            cause(),
            0,
        ));
        assert!(b.process().is_empty());
        assert_eq!(b.fulfillment.pending().count(), 1);
        b.assert_type(&item, "(u8, bool)");
        b.assert_type(&name, "(char, bool)");
        b.assert_type(&nested, "(usize, S)");
        let option = b.type_("Option<char>");
        b.table.unify(&unknown_self, &option).unwrap();
        b.holds();
        b.assert_type(&later, "char");

        // Operators: the impls for an integer type are not told apart by the type alone,
        // and an integer literal is whatever integer type has the impl.
        let mut b = body(&root, &no_knowns);
        let add = b.require("i32", "core::ops::Add<_>");
        assert!(b.process().is_empty());
        assert_eq!(b.fulfillment.pending().count(), 1);
        let rhs = add.params()[0].as_type().unwrap().clone();
        b.table.unify(&rhs, &Type::I32).unwrap();
        b.holds();
        let literal = b.table.fresh_integer(VarOrigin::Literal {
            span: Span::call_site(),
        });
        let add = b.trait_("core::ops::Add<u64>", &literal);
        b.fulfillment.register(Obligation::new(
            TraitPredicate {
                self_type: literal.clone(),
                trait_: add,
            },
            cause(),
            0,
        ));
        b.holds();
        b.assert_type(&literal, "u64");

        // Inside a generic function, its bounds are what is known about its parameters.
        let function = root.join(ScopePathComponent::Function(Ident::new(
            "generic",
            Span::call_site(),
        )));
        let knowns = definitions
            .scope_bounds(&function, &Knowns::EMPTY, ErrorLevel::Detailed)
            .unwrap()
            .into_knowns();
        let mut b = body(&function, &knowns);
        b.require("T", "Clone");
        b.require("T", "Iterator");
        b.require("Vec<T>", "Clone");
        let known = b.associated_type("T", "Iterator", "Item");
        let through_impl = b.associated_type("T", "IntoIterator", "Item");
        let opaque = b.associated_type("U", "Iterator", "Item");
        b.holds();
        b.assert_type(&known, "u8");
        b.assert_type(&through_impl, "u8");
        let u = b.type_("U");
        let iterator = b.trait_("Iterator", &u);
        assert_eq!(
            b.table.resolve(&opaque),
            Type::from(UnresolvedAssociatedType::new(
                u,
                iterator,
                Ident::new("Item", Span::call_site())
            ))
        );
        b.require("U", "Clone");
        b.fails("U: core::clone::Clone");
    }

    /// The oracle against the real `core` and `alloc`: the impls there are what selection
    /// has to get through for any body at all.
    #[test]
    fn selects_impls_of_loaded_packages() {
        crate::tracing::init_for_test();
        thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(|| {
                let interpreter = Interpreter::builder()
                    .set_cache_enabled(false)
                    .build()
                    .unwrap();
                let package_id = PackageId::new("rintr://test/oracle".into(), "crate".into());
                let dependencies = [("core", &*CORE_PACKAGE_ID), ("alloc", &*ALLOC_PACKAGE_ID)]
                    .into_iter()
                    .map(|(name, id)| {
                        let config = interpreter.package_as_dependency_config(id).unwrap();
                        (name.to_owned(), config)
                    })
                    .collect();
                interpreter
                    .load_package(
                        PackageConfig {
                            package_id: package_id.clone(),
                            crate_name: Ident::new("crate", Span::call_site()),
                            overflow_checks: false,
                            test: false,
                            dependencies,
                        },
                        "main.rs",
                        SOURCE,
                        false,
                    )
                    .unwrap();
                check(&interpreter, &package_id);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
