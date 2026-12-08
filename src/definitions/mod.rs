//! Namespace items and definitions.

mod bounds;
mod conformance;
mod const_;
mod dyn_compat;
mod elision;
mod enum_;
mod fields;
mod function;
mod impl_;
mod impl_trait;
mod method;
mod parameter;
mod repr;
mod static_;
mod struct_;
mod trait_;
mod trait_alias;
mod trait_impl;
mod type_alias;
mod union_;

#[expect(unused_imports)]
pub use {
    bounds::{Bound, Bounds, Knowns, Requirement, item_bounds, parse_requirements, verify_bound},
    const_::{ConstDefinition, ConstItem},
    dyn_compat::{
        DynCompatibility, dyn_binding_mapping, dyn_trait_impls, dyn_traits,
        method_dyn_compatibility, resolve_trait_object,
    },
    elision::Elision,
    enum_::{
        EnumDefinition, EnumItem, EnumVariantDefinition, EnumVariantDiscriminantValue,
        EnumVariantItem, EnumVariantValueItem,
    },
    fields::{FieldDefinition, FieldsDefinitionKind},
    function::{
        EnclosingGenerics, FunctionDefinition, FunctionImplementation, FunctionItem,
        FunctionItemKind, WrittenGenerics,
    },
    impl_::{InherentImpl, ResolvedInherentImpl},
    impl_trait::{impl_trait_bounds, impl_trait_params, is_impl_trait_param},
    method::MethodDefinition,
    parameter::{
        ConstParameter, ConstParameterValue, DisplayValues, ParamMapping, Parameter,
        ParameterValue, Parameters, SubstitutionContext, UnknownConstParamValue,
        evaluate_const_param_expr, evaluate_const_param_expr_from_syn_type, lifetime_param_count,
        unwrap_const_arg_expr,
    },
    repr::{Repr, ReprItemKind, ReprKind},
    static_::{StaticDefinition, StaticItem},
    struct_::{StructDefinition, StructDefinitionKind, StructItem, StructValueItem},
    trait_::{
        TraitDefinition, TraitInstance, TraitItem, TraitItemItem, TraitItemItemKind, TraitPath,
    },
    trait_alias::{TraitAliasDefinition, TraitAliasItem},
    trait_impl::{
        ResolvedTraitImpl, TraitImpl, TraitImplItem, TraitImplItemInfo, TraitImplItemKind,
    },
    type_alias::{TypeAliasDefinition, TypeAliasItem},
    union_::{UnionDefinition, UnionItem},
};

use {
    crate::{
        Context, bail,
        definitions::{impl_::InherentImplItem, trait_impl::AssociatedTypeDefinition},
        error::{ErrorLevel, Result},
        namespace::NamespaceKind,
        packages::Definitions,
        type_::{Type, TypeParameter},
    },
    derive_more::From,
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::Ident,
};

/// An `impl` block, inherent or trait, as registered during impl registration.
///
/// Looked up by the scope path of the block itself, which is how a scope nested inside an
/// `impl` -- a method, an associated type -- finds the syntax that declares its generics.
#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum ImplRef {
    Inherent(InherentImpl),
    Trait(TraitImpl),
}

impl ImplRef {
    pub fn syn_item(&self) -> Option<&Arc<syn::ItemImpl>> {
        match self {
            ImplRef::Inherent(impl_) => impl_.syn_item(),
            ImplRef::Trait(impl_) => impl_.syn_item(),
        }
    }
}

/// Information about an impl item and its parent impl.
#[derive(Debug, Clone, From)]
pub enum ImplItem {
    Inherent(InherentImplItem),
    Trait(TraitImplItem),
}

impl ImplItem {
    #[expect(dead_code)]
    pub fn ident(&self) -> &Ident {
        match self {
            ImplItem::Inherent(item) => item.ident(),
            ImplItem::Trait(item) => item.ident(),
        }
    }

    pub fn impl_params(&self) -> &[Parameter] {
        match self {
            ImplItem::Inherent(item) => item.impl_().params(),
            ImplItem::Trait(item) => item.trait_impl().params(),
        }
    }

    pub fn resolved(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<ImplItemDefinition> {
        match self {
            ImplItem::Inherent(item) => item
                .impl_()
                .resolved(context, error_level)?
                .item(item.ident())
                .cloned(),
            ImplItem::Trait(item) => item
                .trait_impl()
                .resolved(context, error_level)?
                .item(item.ident())
                .cloned(),
        }
    }

    pub fn namespace(&self) -> NamespaceKind {
        match self {
            ImplItem::Inherent(_) => NamespaceKind::Value,
            ImplItem::Trait(item) => item.kind().namespace(),
        }
    }
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum ImplItemDefinitionOrError {
    Definition(ImplItemDefinition),
    Error(Ident, crate::Error),
}

impl ImplItemDefinitionOrError {
    pub fn ident(&self) -> &Ident {
        match self {
            ImplItemDefinitionOrError::Definition(item) => item.ident(),
            ImplItemDefinitionOrError::Error(ident, _error) => ident,
        }
    }

    pub fn to_result(&self) -> Result<&ImplItemDefinition> {
        match self {
            ImplItemDefinitionOrError::Definition(item) => Ok(item),
            ImplItemDefinitionOrError::Error(_ident, error) => Err(error.clone()),
        }
    }

    pub fn to_result_mut(&mut self) -> Result<&mut ImplItemDefinition> {
        match self {
            ImplItemDefinitionOrError::Definition(item) => Ok(item),
            ImplItemDefinitionOrError::Error(_ident, error) => Err(error.clone()),
        }
    }
}

/// Item of an impl block (with resolved types).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, From)]
pub enum ImplItemDefinition {
    Method(MethodDefinition),
    Const(ConstDefinition),
    Type(AssociatedTypeDefinition),
}

impl ImplItemDefinition {
    pub fn ident(&self) -> &Ident {
        match self {
            ImplItemDefinition::Method(item) => item.ident(),
            ImplItemDefinition::Const(item) => item.ident(),
            ImplItemDefinition::Type(item) => item.ident(),
        }
    }

    pub fn as_const(&self) -> Option<&ConstDefinition> {
        if let Self::Const(definition) = self {
            Some(definition)
        } else {
            None
        }
    }

    pub fn as_method(&self) -> Option<&MethodDefinition> {
        if let Self::Method(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_method_mut(&mut self) -> Option<&mut MethodDefinition> {
        if let Self::Method(v) = self {
            Some(v)
        } else {
            None
        }
    }

    /// Returns `true` if the impl item definition is [`Method`].
    ///
    /// [`Method`]: ImplItemDefinition::Method
    #[must_use]
    pub fn is_method(&self) -> bool {
        matches!(self, Self::Method(..))
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        match self {
            Self::Method(definition) => Ok(Self::Method(definition.substitute_params(context)?)),
            Self::Const(definition) => Ok(Self::Const(definition.substitute_params(context)?)),
            Self::Type(definition) => Ok(Self::Type(definition.substitute_params(context)?)),
        }
    }

    // TODO: better naming
    pub fn substitute_params_only(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        match self {
            Self::Method(definition) => {
                Ok(Self::Method(definition.substitute_params_only(context)?))
            }
            Self::Const(definition) => Ok(Self::Const(definition.substitute_params_only(context)?)),
            Self::Type(definition) => Ok(Self::Type(definition.substitute_params(context)?)),
        }
    }

    pub fn description_for_error(&self) -> String {
        match self {
            Self::Method(item) => format!("method `{}`", item.ident()),
            Self::Const(item) => format!("const `{}`", item.ident()),
            Self::Type(item) => format!("associated type `{}`", item.ident()),
        }
    }

    pub fn params(&self) -> Option<&Parameters> {
        match self {
            ImplItemDefinition::Method(item) => Some(item.as_function().params()),
            ImplItemDefinition::Const(_) => None,
            ImplItemDefinition::Type(item) => Some(item.params()),
        }
    }

    pub fn namespace(&self) -> NamespaceKind {
        match self {
            ImplItemDefinition::Method(_) | ImplItemDefinition::Const(_) => NamespaceKind::Value,
            ImplItemDefinition::Type(_) => NamespaceKind::Type,
        }
    }

    pub fn as_type(&self) -> Option<&AssociatedTypeDefinition> {
        if let Self::Type(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn impl_or_trait_params(&self) -> Result<&Parameters> {
        match self {
            ImplItemDefinition::Method(item) => item
                .as_function()
                .impl_or_trait_params()
                .context(ErrorLevel::Detailed, "missing impl generics for method"),
            ImplItemDefinition::Const(item) => item
                .impl_or_trait_params()
                .context(ErrorLevel::Detailed, "missing impl generics for impl const"),
            ImplItemDefinition::Type(item) => Ok(item.impl_or_trait_params()),
        }
    }

    pub fn append_bounds(&mut self, bounds: &Bounds) -> Result<()> {
        let type_params = match self {
            ImplItemDefinition::Method(item) => {
                item.as_function_mut()
                    .impl_or_trait_params_mut()
                    .context(ErrorLevel::Detailed, "missing impl generics for method")?
            }
            ImplItemDefinition::Const(item) => item
                .impl_or_trait_params_mut()
                .context(ErrorLevel::Detailed, "missing impl generics for impl const")?,
            // TODO: fetch (possibly instantiated) `TraitDefinition` for params.
            ImplItemDefinition::Type(_item) => bail!(
                ErrorLevel::Detailed,
                "unsupported impl_or_trait_params for associated type"
            ),
        };
        type_params.append_bounds(bounds);
        Ok(())
    }

    /// Returns `true` if the impl item definition is [`Type`].
    ///
    /// [`Type`]: ImplItemDefinition::Type
    #[allow(dead_code)]
    #[must_use]
    pub fn is_type(&self) -> bool {
        matches!(self, Self::Type(..))
    }
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum StructOrVariantDefinition {
    Struct(StructDefinition),
    Variant(EnumVariantDefinition),
}

impl StructOrVariantDefinition {
    pub fn as_type(&self) -> Type {
        match &self {
            StructOrVariantDefinition::Struct(definition) => {
                Type::Struct(definition.as_type().clone())
            }
            StructOrVariantDefinition::Variant(definition) => {
                Type::Enum(definition.enum_().as_type().clone())
            }
        }
    }

    pub fn description_for_error(&self) -> String {
        match self {
            StructOrVariantDefinition::Struct(item) => {
                format!("struct `{}`", item.struct_scope_path())
            }
            StructOrVariantDefinition::Variant(item) => item.description_for_error(),
        }
    }

    pub fn fields(&self) -> &FieldsDefinitionKind {
        match self {
            StructOrVariantDefinition::Struct(definition) => definition.fields(),
            StructOrVariantDefinition::Variant(definition) => definition.fields(),
        }
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        match self {
            StructOrVariantDefinition::Struct(definition) => {
                definition.substitute_params(context).map(Self::from)
            }
            StructOrVariantDefinition::Variant(definition) => {
                definition.substitute_params(context).map(Self::from)
            }
        }
    }

    #[allow(dead_code)]
    pub fn as_struct(&self) -> Option<&StructDefinition> {
        if let Self::Struct(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn as_variant(&self) -> Option<&EnumVariantDefinition> {
        if let Self::Variant(v) = self {
            Some(v)
        } else {
            None
        }
    }
}

/// What a braced literal or pattern (`Foo { .. }`) can refer to.
///
/// [`StructOrVariantDefinition`] is the narrower set, for the
/// contexts a union cannot occur in: a tuple or unit form, which is reached through the
/// value namespace that a union never enters.
#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum StructVariantOrUnionDefinition {
    Struct(StructDefinition),
    Variant(EnumVariantDefinition),
    Union(UnionDefinition),
}

impl StructVariantOrUnionDefinition {
    pub fn as_type(&self) -> Type {
        match self {
            Self::Struct(definition) => Type::Struct(definition.as_type().clone()),
            Self::Variant(definition) => Type::Enum(definition.enum_().as_type().clone()),
            Self::Union(definition) => Type::Union(definition.as_type()),
        }
    }

    pub fn description_for_error(&self) -> String {
        match self {
            Self::Struct(item) => format!("struct `{}`", item.struct_scope_path()),
            Self::Variant(item) => item.description_for_error(),
            Self::Union(item) => item.description_for_error(),
        }
    }

    pub fn fields(&self) -> &FieldsDefinitionKind {
        match self {
            Self::Struct(definition) => definition.fields(),
            Self::Variant(definition) => definition.fields(),
            Self::Union(definition) => definition.fields(),
        }
    }

    pub fn params(&self) -> &Parameters {
        match self {
            Self::Struct(definition) => definition.params(),
            Self::Variant(definition) => definition.enum_().params(),
            Self::Union(definition) => definition.params(),
        }
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        match self {
            Self::Struct(definition) => definition.substitute_params(context).map(Self::from),
            Self::Variant(definition) => definition.substitute_params(context).map(Self::from),
            Self::Union(definition) => definition.substitute_params(context).map(Self::from),
        }
    }

    pub fn as_variant(&self) -> Option<&EnumVariantDefinition> {
        if let Self::Variant(v) = self {
            Some(v)
        } else {
            None
        }
    }

    pub fn is_union(&self) -> bool {
        matches!(self, Self::Union(_))
    }
}

impl From<StructOrVariantDefinition> for StructVariantOrUnionDefinition {
    fn from(value: StructOrVariantDefinition) -> Self {
        match value {
            StructOrVariantDefinition::Struct(definition) => Self::Struct(definition),
            StructOrVariantDefinition::Variant(definition) => Self::Variant(definition),
        }
    }
}

pub struct ImplOrTraitInfo<'a> {
    self_type: &'a Type,
    trait_instance: Option<&'a TraitInstance>,
    params: &'a Parameters,
    knowns: &'a Knowns,
}
