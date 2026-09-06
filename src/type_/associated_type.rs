use {
    crate::{
        PackageId,
        definitions::TraitInstance,
        error::{Context, ErrorLevel, Result},
        packages::Definitions,
        packages::TraitRequest,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::fmt::Display,
    syn::Ident,
};

// TODO: remove
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnresolvedAssociatedType {
    self_type: Box<Type>,
    trait_: TraitInstance,
    ident: Ident,
}

impl UnresolvedAssociatedType {
    pub fn new(self_type: Type, trait_: TraitInstance, ident: Ident) -> Self {
        Self {
            self_type: Box::new(self_type),
            trait_,
            ident,
        }
    }

    pub fn description_for_error(&self) -> String {
        format!("associated type `{}`", self)
    }

    pub fn owner_package(&self) -> &PackageId {
        self.self_type.owner_package()
    }

    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Type> {
        let new_self_type =
            self.self_type
                .substitute_params(context, span, mapping, error_level)?;
        let new_trait = self
            .trait_
            .substitute_params(context, span, mapping, error_level)?;
        if !new_self_type.has_type_params() {
            let impl_ = context
                .trait_impl(
                    &new_self_type,
                    TraitRequest::Instance(&new_trait),
                    span,
                    error_level,
                )
                .map_err(|err| {
                    err.with_first_message(
                        format!(
                            "cannot resolve associated type: \
                        missing `impl {new_trait} for {new_self_type}`"
                        ),
                        Some("missing trait implementation".into()),
                    )
                })?;
            let resolved = impl_
                .item(&self.ident)?
                .as_type()
                .context(error_level, "item type mismatch: expected associated type")?
                .type_()
                .context(error_level, "missing associated item type in impl")?
                .clone();
            return Ok(resolved);
        }

        Ok(Self::new(new_self_type, new_trait, self.ident.clone()).into())
    }

    pub fn self_type(&self) -> &Type {
        &self.self_type
    }

    pub fn trait_(&self) -> &TraitInstance {
        &self.trait_
    }

    pub fn ident(&self) -> &Ident {
        &self.ident
    }
}

impl Display for UnresolvedAssociatedType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<{} as {}>::{}", self.self_type, self.trait_, self.ident)
    }
}
