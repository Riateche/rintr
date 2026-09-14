use {
    crate::{
        ScopePath,
        definitions::{ParamMapping, TraitInstance},
        ensure,
        error::{Error, ErrorId, ErrorLevel, Result, unsupported},
        operators::WELL_KNOWN_TRAITS,
        packages::Definitions,
        path_resolver::{PathContext, resolve_path_as_trait},
        type_::{Type, syn_type_to_type},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::{Token, punctuated::Punctuated, spanned::Spanned},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Requirement {
    Trait(TraitInstance),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Bound {
    Type {
        type_: Type,
        requirements: Vec<Requirement>,
        span: Span,
    },
    // TODO: lifetime bound
}

pub fn parse_requirements(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    self_type: &Type,
    bounds: &Punctuated<syn::TypeParamBound, Token![+]>,
    error_level: ErrorLevel,
) -> Result<Vec<Requirement>> {
    let mut requirements = Vec::new();
    for bound in bounds {
        #[expect(clippy::single_match)]
        match bound {
            syn::TypeParamBound::Trait(bound) => {
                // Ignore auto trait opt-out (e.g. `?Sized`).
                // Auto traits are not fully supported yet.
                if matches!(bound.modifier, syn::TraitBoundModifier::Maybe(_)) {
                    continue;
                }
                ensure!(
                    bound.lifetimes.is_none(),
                    unsupported(bound, "for<> trait bound", error_level)
                );
                let trait_ = resolve_path_as_trait(
                    context,
                    scope_path,
                    &bound.path,
                    self_type,
                    PathContext::Regular,
                    error_level,
                )?;
                requirements.push(Requirement::Trait(trait_));
            }
            syn::TypeParamBound::Lifetime(_)
            | syn::TypeParamBound::PreciseCapture(_)
            | syn::TypeParamBound::Verbatim(_)
            | _ => {}
        }
    }
    Ok(requirements)
}

impl Bound {
    pub fn parse(
        context: Definitions<'_>,
        scope_path: &ScopePath,
        type_: &syn::Type,
        bounds: &Punctuated<syn::TypeParamBound, Token![+]>,
        span: Span,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let type_ = syn_type_to_type(
            context,
            scope_path,
            type_,
            PathContext::Regular,
            error_level,
        )?;

        Ok(Bound::Type {
            requirements: parse_requirements(context, scope_path, &type_, bounds, error_level)?,
            type_,
            span,
        })
    }

    pub fn parse_type_param(
        context: Definitions<'_>,
        scope_path: &ScopePath,
        param: &syn::TypeParam,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let type_ = syn::Type::Path(syn::TypePath {
            qself: None,
            path: syn::Path {
                leading_colon: None,
                segments: [syn::PathSegment {
                    ident: param.ident.clone(),
                    arguments: syn::PathArguments::None,
                }]
                .into_iter()
                .collect(),
            },
        });
        Self::parse(
            context,
            scope_path,
            &type_,
            &param.bounds,
            param.span().into_owned(),
            error_level,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    items: Vec<Bound>,
}

impl Bounds {
    pub fn empty() -> Self {
        Self { items: Vec::new() }
    }

    pub fn append(&mut self, other: &Self) {
        self.items.extend_from_slice(&other.items);
    }

    pub fn add(&mut self, bound: Bound) {
        self.items.push(bound);
    }

    pub fn parse(
        context: Definitions<'_>,
        scope_path: &ScopePath,
        syn_generics: &syn::Generics,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let mut items = Vec::new();
        for param in &syn_generics.params {
            match param {
                syn::GenericParam::Type(param) => {
                    items.push(Bound::parse_type_param(
                        context,
                        scope_path,
                        param,
                        error_level,
                    )?);
                }
                syn::GenericParam::Lifetime(_) => {}
                syn::GenericParam::Const(_) => {}
            }
        }
        for item in syn_generics.where_clause.iter().flat_map(|w| &w.predicates) {
            match item {
                syn::WherePredicate::Lifetime(_) => {}
                syn::WherePredicate::Type(item) => {
                    ensure!(
                        item.lifetimes.is_none(),
                        unsupported(item, "for<> trait bound", error_level)
                    );
                    items.push(Bound::parse(
                        context,
                        scope_path,
                        &item.bounded_ty,
                        &item.bounds,
                        item.span().into_owned(),
                        error_level,
                    )?);
                }
                _ => {}
            }
        }
        Ok(Self { items })
    }

    /// Create a clone of this set of bounds with all types within
    /// substituted according to `mapping`.
    ///
    /// After substitution, any bounds that only contain concrete types
    /// are evaluated. If any bound fails, this function returns an error.
    /// All that succeed are removed from the output `Bounds`.
    ///
    /// Bounds that still contain type parameters after substitution are
    /// kept in the output `Bounds`.
    pub fn substitute_params(
        &self,
        context: Definitions<'_>,
        mapping: &ParamMapping,
        known_impl: Option<&(Type, TraitInstance)>,
        error_level: ErrorLevel,
    ) -> Result<Bounds> {
        let mut new_items = Vec::new();
        for bound in &self.items {
            let (type_, requirements, span) = match bound {
                super::bounds::Bound::Type {
                    type_,
                    requirements,
                    span,
                } => (type_, requirements, span),
            };
            let new_type = type_.substitute_params(context, mapping, error_level)?;
            let mut new_requirements = Vec::new();
            for requirement in requirements {
                match requirement {
                    Requirement::Trait(trait_instance) => {
                        let new_trait_instance =
                            trait_instance.substitute_params(context, mapping, error_level)?;
                        if new_trait_instance.trait_().trait_path()
                            == &WELL_KNOWN_TRAITS.pointee_sized
                            || new_trait_instance.trait_().trait_path() == &WELL_KNOWN_TRAITS.sized
                        {
                            continue;
                        }

                        // TODO: replace with proper tuple support
                        if new_trait_instance.trait_().trait_path() == &WELL_KNOWN_TRAITS.copy
                            && new_type == Type::UNIT
                        {
                            continue;
                        }

                        // core's `impl<T: Copy, const N: usize> Copy for [T; N]` is registered under
                        // `TypeKey::Array(Any)` and so is never a candidate for a concrete
                        // element type, which would leave `T: Copy` unsatisfiable for every
                        // array. `is_copy` answers it structurally instead.
                        // TODO: it should recognize real `impl Copy for [T; N]` that exists in core source.
                        if new_trait_instance.trait_().trait_path() == &WELL_KNOWN_TRAITS.copy
                            && matches!(new_type, Type::Array(_))
                            && context.is_copy(&new_type)
                        {
                            continue;
                        }

                        if new_trait_instance.trait_().trait_path() == &WELL_KNOWN_TRAITS.tuple
                            && new_type.is_tuple()
                        {
                            continue;
                        }
                        if new_trait_instance.trait_().trait_path() == &WELL_KNOWN_TRAITS.fn_once
                            && let Type::Fn(type_) = &new_type
                            && new_trait_instance.params().len() == 1
                            && let Some(trait_fn_args) = new_trait_instance.params()[0]
                                .as_type()
                                .and_then(|t| t.as_tuple())
                            && type_.arguments().len() == trait_fn_args.fields().len()
                            && type_
                                .arguments()
                                .iter()
                                .zip(trait_fn_args.fields())
                                .all(|(type_arg, trait_arg)| type_arg == trait_arg)
                        {
                            // TODO: check FnOnce/Fn/FnMut calling requirements,
                            // check return type
                            continue;
                        }
                        if known_impl == Some(&(new_type.clone(), new_trait_instance.clone())) {
                            continue;
                        }
                        if new_type.has_type_params()
                            || new_trait_instance
                                .params()
                                .iter()
                                .any(|p| p.as_type().is_some_and(|t| t.has_type_params()))
                        {
                            new_requirements.push(Requirement::Trait(new_trait_instance));
                        } else {
                            let trait_impl = context
                                .trait_impl(&new_type, (&new_trait_instance).into(), error_level)
                                .map_err(|err| {
                                    Error::new_spanless_with_secondary(
                                        ErrorId::TraitBoundNotSatisfied,
                                        format!(
                                            "the trait bound `{}: {}` is not satisfied",
                                            new_type, new_trait_instance
                                        ),
                                        "unsatisfied trait bound",
                                        error_level,
                                    )
                                    .with_detail(span, "trait bound introduced here")
                                    .with_details(err.details())
                                })?;
                            new_items.extend_from_slice(trait_impl.generics().bounds().items());
                        }
                    }
                }
            }
            if !new_requirements.is_empty() {
                new_items.push(Bound::Type {
                    type_: new_type,
                    requirements: new_requirements,
                    span: span.clone(),
                });
            }
        }

        Ok(Bounds { items: new_items })
    }

    pub fn items(&self) -> &[Bound] {
        &self.items
    }

    pub fn trait_impls(&self, type_: &Type) -> Vec<TraitInstance> {
        let mut output = Vec::new();
        for bound in &self.items {
            let Bound::Type {
                type_: bound_type,
                requirements,
                ..
            } = bound;
            if bound_type == type_ {
                for requirement in requirements {
                    match requirement {
                        Requirement::Trait(trait_instance) => output.push(trait_instance.clone()),
                    }
                }
            }
        }
        output
    }
}
