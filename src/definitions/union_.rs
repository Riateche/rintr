//! `union` types.

use {
    crate::{
        bail,
        definitions::{
            FieldsDefinitionKind, Knowns, Parameter, Parameters, Repr, ReprItemKind,
            SubstitutionContext,
        },
        error::{Error, ErrorId, ErrorLevel, Result},
        packages::Definitions,
        scope_path::ScopePath,
        type_::{LifetimeParameter, UnionType},
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::Ident,
};

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct UnionItemInner {
    union_scope_path: ScopePath,
    params: Vec<Parameter>,
    lifetime_params: Vec<LifetimeParameter>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    item: Arc<syn::ItemUnion>,
}

/// Type namespace item corresponding to a `union`.
///
/// `UnionItem` is created and registered during scope initialization phase.
/// It can be used later at execution stage to obtain a `UnionDefinition`.
///
/// There is no value namespace counterpart, as there is for a struct: a union's fields are
/// always named, so it has neither a constructor function nor a unit value.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnionItem(#[serde(with = "serde_rc")] Arc<UnionItemInner>);

impl PartialEq for UnionItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl UnionItem {
    pub fn new(
        union_scope_path: ScopePath,
        params: Vec<Parameter>,
        lifetime_params: Vec<LifetimeParameter>,
        item: Arc<syn::ItemUnion>,
    ) -> Self {
        Self(Arc::new(UnionItemInner {
            union_scope_path,
            params,
            lifetime_params,
            item,
        }))
    }

    pub fn union_scope_path(&self) -> &ScopePath {
        &self.0.union_scope_path
    }

    pub fn syn_generics(&self) -> &syn::Generics {
        &self.0.item.generics
    }

    pub fn params(&self) -> &[Parameter] {
        &self.0.params
    }

    /// The lifetime parameters the union declares, in order.
    pub fn lifetime_params(&self) -> &[LifetimeParameter] {
        &self.0.lifetime_params
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<UnionDefinition> {
        let path = &self.0.union_scope_path;
        context
            .package_caches(path.package_id())?
            .unions
            .get_or_compute(
                path,
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        &self.0.item.ident,
                        format!("cannot resolve union `{path}` because it depends on itself"),
                        "cyclic definition",
                        error_level,
                    )
                },
                || {
                    UnionDefinition::parse(
                        context,
                        path,
                        &self.0.item,
                        self.0.params.clone(),
                        error_level,
                    )
                },
            )
    }

    pub fn description_for_error(&self) -> String {
        format!("union `{}`", self.0.item.ident)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct UnionDefinitionInner {
    union_scope_path: ScopePath,
    ident: Ident,
    fields: FieldsDefinitionKind,
    params: Parameters,
    repr: Repr,
}

/// `union` item with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnionDefinition(#[serde(with = "serde_rc")] Arc<UnionDefinitionInner>);

impl UnionDefinition {
    pub fn parse(
        context: Definitions<'_>,
        union_scope_path: &ScopePath,
        item: &syn::ItemUnion,
        type_parameters: Vec<Parameter>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        if item.fields.named.is_empty() {
            bail!(Error::new(
                ErrorId::EmptyUnion,
                &item.ident,
                "unions cannot have zero fields".to_owned(),
                "no fields",
                error_level,
            ));
        }
        // Unions, like structs, don't inherit knowns from outer items.
        let bounds = context.scope_bounds(union_scope_path, &Knowns::EMPTY, error_level)?;
        let knowns = bounds.to_knowns();
        // TODO: Rust also requires every field to be `Copy` or wrapped in `ManuallyDrop<_>`
        // (E0740), which is not checked yet. `ManuallyDrop` is an ordinary struct here, so
        // its contents still count towards drop glue, and the check would reject core's
        // `MaybeUninit<T>` -- a union over `ManuallyDrop<T>`. Worth adding once
        // `ManuallyDrop` is modelled; until then nothing legal is turned away, and a
        // union's fields are never dropped regardless of what they contain.
        let fields = FieldsDefinitionKind::parse_named(
            context,
            union_scope_path,
            &item.fields,
            &knowns,
            error_level,
        )?;
        Ok(Self(Arc::new(UnionDefinitionInner {
            union_scope_path: union_scope_path.clone(),
            ident: item.ident.clone(),
            fields,
            params: Parameters::new(type_parameters, bounds),
            repr: Repr::parse(&item.attrs, ReprItemKind::Union, error_level)?,
        })))
    }

    pub fn fields(&self) -> &FieldsDefinitionKind {
        &self.0.fields
    }

    pub fn repr(&self) -> Repr {
        self.0.repr
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn params(&self) -> &Parameters {
        &self.0.params
    }

    pub fn union_scope_path(&self) -> &ScopePath {
        &self.0.union_scope_path
    }

    pub fn as_type(&self) -> UnionType {
        UnionType::new(
            self.0.union_scope_path.clone(),
            self.0.params.values().to_vec(),
        )
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let params = self.0.params.substitute_params(context)?;
        let knowns = params.bounds().to_knowns().with(context.knowns.clone());
        let context = context.with_knowns(&knowns);

        Ok(Self(Arc::new(UnionDefinitionInner {
            params,
            union_scope_path: self.0.union_scope_path.clone(),
            ident: self.0.ident.clone(),
            fields: self.0.fields.substitute_params(context)?,
            repr: self.0.repr,
        })))
    }

    pub fn description_for_error(&self) -> String {
        format!("union `{}`", self.0.ident)
    }
}
