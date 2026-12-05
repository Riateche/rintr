use {
    crate::{
        Error, ErrorId, ErrorLevel, Result, ScopePath,
        definitions::{Bound, Knowns, Parameter, Parameters, TraitInstance, parse_requirements},
        ensure,
        error::{Context, unsupported},
        packages::Definitions,
        path_resolver::{PathContext, ResolutionContext},
        type_::{LifetimeParameter, Type, TypeParameter},
    },
    serde::{Deserialize, Serialize},
    std::{
        fmt::Display,
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct TraitAliasItemInner {
    trait_alias_scope_path: ScopePath,
    /// The implicit `Self` parameter first, as a trait's own parameters are stored.
    params: Vec<Parameter>,
    lifetime_params: Vec<LifetimeParameter>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    item: Arc<syn::ItemTraitAlias>,
}

/// Type namespace item corresponding to a trait alias (`trait Thin = Pointee<Metadata = ()>`).
///
/// A trait alias is not a trait: it names a list of bounds, and the only thing that can be
/// done with it is to stand in for them where bounds are expected. Like a type alias it has
/// a scope of its own, holding the generic parameters it is declared with, and the bounds it
/// names are resolved there.
///
/// `TraitAliasItem` is created and registered during scope initialization phase.
/// It can be used later at type check stage to obtain a `TraitAliasDefinition`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraitAliasItem(#[serde(with = "serde_rc")] Arc<TraitAliasItemInner>);

impl PartialEq for TraitAliasItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for TraitAliasItem {}
impl Hash for TraitAliasItem {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl TraitAliasItem {
    pub fn new(
        trait_alias_scope_path: ScopePath,
        params: Vec<Parameter>,
        lifetime_params: Vec<LifetimeParameter>,
        item: Arc<syn::ItemTraitAlias>,
    ) -> Self {
        Self(Arc::new(TraitAliasItemInner {
            trait_alias_scope_path,
            params,
            lifetime_params,
            item,
        }))
    }

    #[allow(dead_code)]
    pub fn ident(&self) -> &Ident {
        &self.0.item.ident
    }

    pub fn trait_alias_scope_path(&self) -> &ScopePath {
        &self.0.trait_alias_scope_path
    }

    pub fn syn_generics(&self) -> &syn::Generics {
        &self.0.item.generics
    }

    /// The type the alias's bounds are about. Filled in with the type the alias is applied
    /// to, wherever it is used.
    pub fn self_param(&self) -> Result<&TypeParameter> {
        self.0.params[0].as_type().context(
            ErrorLevel::Detailed,
            "first trait alias param must be the `Self` type",
        )
    }

    /// The alias's generic parameters, excluding the implicit `Self`.
    /// The lifetime parameters the trait alias declares, in order.
    #[allow(dead_code)]
    pub fn lifetime_params(&self) -> &[LifetimeParameter] {
        &self.0.lifetime_params
    }

    pub fn explicit_params(&self) -> &[Parameter] {
        self.0.params.get(1..).unwrap_or_default()
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<TraitAliasDefinition> {
        let path = &self.0.trait_alias_scope_path;
        context
            .package_caches(path.package_id())?
            .trait_aliases
            .get_or_compute(
                path,
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        &self.0.item.ident,
                        format!("cannot resolve trait alias `{path}` because it depends on itself"),
                        "cyclic definition",
                        error_level,
                    )
                },
                || {
                    TraitAliasDefinition::parse(
                        context,
                        path,
                        &self.0.item,
                        self.self_param()?.clone(),
                        self.0.params.clone(),
                        error_level,
                    )
                },
            )
    }

    pub fn description_for_error(&self) -> String {
        format!("trait alias `{}`", self.0.trait_alias_scope_path)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct TraitAliasDefinitionInner {
    trait_alias_scope_path: ScopePath,
    ident: Ident,
    params: Parameters,
    self_param: TypeParameter,
    traits: Vec<TraitInstance>,
    bindings: Vec<Bound>,
}

/// Trait alias with resolved traits.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraitAliasDefinition(#[serde(with = "serde_rc")] Arc<TraitAliasDefinitionInner>);

impl Display for TraitAliasDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "trait {}", self.0.ident)
    }
}

impl PartialEq for TraitAliasDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for TraitAliasDefinition {}
impl Hash for TraitAliasDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl TraitAliasDefinition {
    /// Resolve the alias once, into the traits it names.
    ///
    /// The list is flat: an alias naming another alias contributes what that one names, so
    /// nothing downstream has to expand anything a second time. A cyclic alias is caught by
    /// the cache this is parsed into, which is what makes the recursion safe.
    ///
    /// Every instance speaks about `self_param`, the alias's own `Self`; a use site
    /// substitutes the type it is applied to, along with the alias's generic arguments.
    pub fn parse(
        context: Definitions<'_>,
        trait_alias_scope_path: &ScopePath,
        item: &syn::ItemTraitAlias,
        self_param: TypeParameter,
        params: Vec<Parameter>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        // A trait alias does not inherit knowns from outer items.
        let bounds = context.scope_bounds(trait_alias_scope_path, &Knowns::EMPTY, error_level)?;
        let knowns = bounds.clone().into_knowns();
        let self_type = Type::Parameter(self_param.clone());
        let mut traits = Vec::new();
        for bound in &item.bounds {
            // Other kinds of bounds are not supported yet,
            // and some of them are not even allowed on trait aliases.
            let syn::TypeParamBound::Trait(bound) = bound else {
                continue;
            };
            // Auto trait opt-out (e.g. `?Sized`) is not supported yet.
            if bound.maybe.is_some() {
                continue;
            }
            ensure!(
                bound.lifetimes.is_none(),
                unsupported(bound, "for<> trait bound", error_level)
            );
            // An alias naming another alias contributes what that one names, so what is
            // stored is always a flat list of traits.
            traits.extend(
                ResolutionContext {
                    definitions: context,
                    scope_path: trait_alias_scope_path,
                    knowns: &knowns,
                    error_level,
                }
                .resolve_path_as_trait_bound(&bound.path, &self_type, PathContext::Regular, None)?
                .traits,
            );
        }
        // What the alias says about associated types (e.g. `Metadata = ()` in
        // `trait Thin = Pointee<Metadata = ()>`), and what the aliases it names say.
        let bindings = parse_requirements(
            context,
            trait_alias_scope_path,
            &knowns,
            &self_type,
            &item.bounds,
            error_level,
        )?
        .into_iter()
        .filter(|bound| matches!(bound, Bound::AssociatedType { .. }))
        .collect();
        Ok(Self(Arc::new(TraitAliasDefinitionInner {
            trait_alias_scope_path: trait_alias_scope_path.clone(),
            ident: item.ident.clone(),
            params: Parameters::new(params, bounds),
            self_param,
            traits,
            bindings,
        })))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    #[allow(dead_code)]
    pub fn params(&self) -> &Parameters {
        &self.0.params
    }

    /// Implicit `Self` type parameter.
    pub fn self_param(&self) -> &TypeParameter {
        &self.0.self_param
    }

    pub fn traits(&self) -> &[TraitInstance] {
        &self.0.traits
    }

    /// The associated types the alias gives a value to, as [`Bound::AssociatedType`]s
    /// about the alias's own `Self`.
    pub fn bindings(&self) -> &[Bound] {
        &self.0.bindings
    }

    #[allow(dead_code)]
    pub fn trait_alias_scope_path(&self) -> &ScopePath {
        &self.0.trait_alias_scope_path
    }

    #[allow(dead_code)]
    pub fn description_for_error(&self) -> String {
        format!("trait alias `{}`", self.ident())
    }
}

const _: () = const {
    const fn assert_send<T: Send>() {}

    assert_send::<TraitAliasDefinition>();
};
