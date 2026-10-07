use {
    crate::{
        PackageId,
        definitions::{SubstitutionContext, TraitInstance},
        error::{Context, Result},
        packages::TraitRequest,
        type_::Type,
    },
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

    fn promote(&self, context: SubstitutionContext<'_>) -> Result<Type> {
        let impl_ = context
            .definitions
            .trait_impl(
                &self.self_type,
                TraitRequest::Instance(&self.trait_),
                context.knowns,
                context.error_level,
            )
            .map_err(|err| {
                err.with_first_message(
                    format!(
                        "cannot resolve associated type: \
                        missing `impl {} for {}`",
                        self.trait_, self.self_type,
                    ),
                    Some("missing trait implementation".into()),
                )
            })?;
        let resolved = impl_
            .item(&self.ident)?
            .as_type()
            .context(
                context.error_level,
                "item type mismatch: expected associated type",
            )?
            .type_()
            .context(context.error_level, "missing associated item type in impl")?
            .clone();
        Ok(resolved)
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Type> {
        let new_self_type = self.self_type.substitute_params(context)?;
        let new_trait = self.trait_.substitute_params(context)?;
        let new_type = Self::new(new_self_type, new_trait, self.ident.clone());
        if new_type.self_type.has_params() {
            // Trying to promote here could cause infinite recursion.
            return Ok(new_type.into());
        }
        match new_type.promote(context) {
            Ok(type_) => Ok(type_),
            Err(err) => {
                if new_type.self_type.has_params() {
                    Ok(new_type.into())
                } else {
                    Err(err)
                }
            }
        }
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
