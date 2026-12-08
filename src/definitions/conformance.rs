//! Whether a trait `impl` matches the trait it implements.
//!
//! An `impl` has to define the items the trait declares
//! and no others, each as the kind of item the trait declares, and each of them fits its
//! declaration -- a method by its receiver, generic parameters, arguments, types and
//! bounds, a const by its type, an associated type by the bounds the trait puts on it.
//!
//! [`check_items`] needs nothing but the syntax and runs when the `impl` is registered.
//! The rest compares resolved types, so [`Conformance`] runs as the `impl` is resolved.
//! Either way an `impl` that does not match fails to load.
//!
//! Lifetimes take no part in comparing types here: that is left to the borrow checker.

use {
    crate::{
        bail,
        definitions::{
            Bound, Bounds, ConstDefinition, ImplItemDefinition, Knowns, MethodDefinition,
            ParamMapping, Parameter, SubstitutionContext, TraitInstance, TraitItem, TraitItemItem,
            TraitItemItemKind, bounds::verify_builtin_bound, is_impl_trait_param,
        },
        error::{Error, ErrorId, ErrorLevel, Result},
        infer::Matcher,
        packages::Definitions,
        type_::{Type, UnresolvedAssociatedType},
    },
    itertools::Itertools,
    proc_macro2::{Span, TokenStream, TokenTree},
    quote::ToTokens,
    std::fmt::Display,
    syn::{Ident, spanned::Spanned},
};

/// Tells the parameters of one kind from the others.
type ParameterKindTest = fn(&Parameter) -> bool;

/// Which of the three kinds an associated item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemKind {
    Method,
    Const,
    Type,
}

impl ItemKind {
    fn of(kind: &TraitItemItemKind) -> Self {
        match kind {
            TraitItemItemKind::Method { .. } => ItemKind::Method,
            TraitItemItemKind::Const { .. } => ItemKind::Const,
            TraitItemItemKind::Type { .. } => ItemKind::Type,
        }
    }

    fn name(self) -> &'static str {
        match self {
            ItemKind::Method => "method",
            ItemKind::Const => "const",
            ItemKind::Type => "type",
        }
    }

    fn associated_name(self) -> &'static str {
        match self {
            ItemKind::Method => "associated method",
            ItemKind::Const => "associated const",
            ItemKind::Type => "associated type",
        }
    }
}

/// Check the items of `item_impl` against the names `trait_` declares: each is a member of
/// the trait, of the kind the trait declares it as, and nothing the trait leaves without a
/// default is missing.
///
/// Returns the trait items the `impl` leaves to their defaults.
pub fn check_items(
    trait_: &TraitItem,
    item_impl: &syn::ItemImpl,
    error_level: ErrorLevel,
) -> Result<Vec<TraitItemItem>> {
    let mut remaining = trait_.items().to_vec();
    for impl_item in &item_impl.items {
        let (ident, kind) = match impl_item {
            syn::ImplItem::Fn(item) => (&item.sig.ident, ItemKind::Method),
            syn::ImplItem::Const(item) => (&item.ident, ItemKind::Const),
            syn::ImplItem::Type(item) => (&item.ident, ItemKind::Type),
            _ => continue,
        };
        if let Some(position) = remaining
            .iter()
            .position(|declared| declared.ident == *ident && ItemKind::of(&declared.kind) == kind)
        {
            remaining.remove(position);
            continue;
        }
        let Some(declared) = trait_.items().iter().find(|item| item.ident == *ident) else {
            bail!(Error::new(
                ErrorId::NotMemberOfTrait,
                ident,
                format!(
                    "{} `{ident}` is not a member of trait `{}`",
                    kind.name(),
                    trait_.ident()
                ),
                format!("not a member of trait `{}`", trait_.ident()),
                error_level,
            ));
        };
        // Otherwise the item is defined twice, which scope initialization reports.
        if ItemKind::of(&declared.kind) != kind {
            bail!(
                Error::new(
                    ErrorId::TraitItemKindMismatch,
                    ident,
                    format!(
                        "item `{ident}` is an {}, which doesn't match its trait `{}`",
                        kind.associated_name(),
                        trait_.ident()
                    ),
                    "does not match trait",
                    error_level,
                )
                .with_detail(&declared.ident, "item in trait")
            );
        }
    }

    let missing = remaining
        .iter()
        .filter(|item| !item.has_default)
        .collect_vec();
    if !missing.is_empty() {
        let names = missing
            .iter()
            .map(|item| format!("`{}`", item.ident))
            .collect::<Vec<_>>()
            .join(", ");
        let mut error = Error::new(
            ErrorId::MissingTraitItems,
            &item_impl.impl_token,
            format!("not all trait items implemented, missing: {names}"),
            format!("missing {names} in implementation"),
            error_level,
        );
        for item in missing {
            error = error.with_detail(&item.ident, format!("`{}` from trait", item.ident));
        }
        bail!(error);
    }
    Ok(remaining)
}

/// Checks the resolved items of one trait `impl` against their declarations.
pub struct Conformance<'a> {
    pub context: Definitions<'a>,
    pub trait_: &'a TraitItem,
    /// What `Self` and the trait's parameters are for this `impl`.
    pub mapping: &'a ParamMapping,
    /// What the items of the `impl` may assume.
    pub knowns: &'a Knowns,
    pub error_level: ErrorLevel,
}

impl Conformance<'_> {
    /// Check `implemented`, written as `implemented_syn`, against `declared`: the trait's
    /// declaration of the item with that name.
    pub fn check_item(
        &self,
        declared: &ImplItemDefinition,
        implemented: &ImplItemDefinition,
        implemented_syn: &syn::ImplItem,
    ) -> Result<()> {
        let Ok(declared_item) = self.trait_.item(implemented.ident()) else {
            return Ok(());
        };
        match (declared, &declared_item.kind, implemented, implemented_syn) {
            (
                ImplItemDefinition::Method(declared),
                TraitItemItemKind::Method {
                    syn_item: declared_syn,
                    ..
                },
                ImplItemDefinition::Method(implemented),
                syn::ImplItem::Fn(implemented_syn),
            ) => self.check_method(
                declared,
                &declared_syn.sig,
                implemented,
                &implemented_syn.sig,
            ),
            (
                ImplItemDefinition::Const(declared),
                TraitItemItemKind::Const {
                    syn_item: declared_syn,
                },
                ImplItemDefinition::Const(implemented),
                syn::ImplItem::Const(implemented_syn),
            ) => self.check_const(declared, declared_syn, implemented, implemented_syn),
            (
                ImplItemDefinition::Type(declared),
                TraitItemItemKind::Type {
                    syn_item: declared_syn,
                },
                ImplItemDefinition::Type(implemented),
                syn::ImplItem::Type(implemented_syn),
            ) => self.check_generics(
                "type",
                &implemented_syn.ident,
                declared.params().params(),
                &generics_span(&declared_syn.generics, &declared_syn.ident),
                implemented.params().params(),
                &generics_span(&implemented_syn.generics, &implemented_syn.ident),
            ),
            // `check_items` already checked that the kinds are the same.
            _ => Ok(()),
        }
    }

    fn check_method(
        &self,
        declared: &MethodDefinition,
        declared_sig: &syn::Signature,
        implemented: &MethodDefinition,
        implemented_sig: &syn::Signature,
    ) -> Result<()> {
        let ident = &implemented_sig.ident;
        let kind = if declared.has_receiver_argument() || implemented.has_receiver_argument() {
            "method"
        } else {
            "associated function"
        };

        match (receiver(declared_sig), receiver(implemented_sig)) {
            (Some(declared_receiver), None) => {
                let written = receiver_for_error(declared_receiver);
                bail!(
                    Error::new(
                        ErrorId::TraitMethodReceiverMismatch,
                        ident,
                        format!(
                            "method `{ident}` has a `{written}` declaration in the trait, but \
                             not in the impl"
                        ),
                        format!("expected `{written}` in impl"),
                        self.error_level,
                    )
                    .with_detail(declared_receiver, format!("`{written}` used in trait"))
                );
            }
            (None, Some(implemented_receiver)) => {
                let written = receiver_for_error(implemented_receiver);
                bail!(
                    Error::new(
                        ErrorId::TraitMethodReceiverMismatch,
                        implemented_receiver,
                        format!(
                            "method `{ident}` has a `{written}` declaration in the impl, but \
                             not in the trait"
                        ),
                        format!("`{written}` used in impl"),
                        self.error_level,
                    )
                    .with_detail(
                        &declared_sig.ident,
                        format!("trait method declared without `{written}`")
                    )
                );
            }
            (Some(_), Some(_)) | (None, None) => {}
        }

        let declared_fn = declared.as_function();
        let implemented_fn = implemented.as_function();
        let declared_params = declared_fn.params().params();
        let implemented_params = implemented_fn.params().params();
        self.check_generics(
            kind,
            ident,
            declared_params,
            &generics_span(&declared_sig.generics, &declared_sig.ident),
            implemented_params,
            &generics_span(&implemented_sig.generics, ident),
        )?;

        let declared_count = declared_sig.inputs.len();
        let implemented_count = implemented_sig.inputs.len();
        if declared_count != implemented_count {
            bail!(
                Error::new(
                    ErrorId::TraitMethodArgumentCountMismatch,
                    &inputs_span(implemented_sig),
                    format!(
                        "method `{ident}` has {} but the declaration in trait `{}::{ident}` has \
                         {declared_count}",
                        counted(implemented_count, "parameter"),
                        self.trait_.ident(),
                    ),
                    format!(
                        "expected {}, found {implemented_count}",
                        counted(declared_count, "parameter")
                    ),
                    self.error_level,
                )
                .with_detail(
                    &inputs_span(declared_sig),
                    format!("trait requires {}", counted(declared_count, "parameter"))
                )
            );
        }

        if early_bound_lifetimes(declared_sig) != early_bound_lifetimes(implemented_sig) {
            bail!(
                Error::new(
                    ErrorId::TraitItemLifetimesMismatch,
                    &generics_span(&implemented_sig.generics, ident),
                    format!(
                        "lifetime parameters or bounds on {kind} `{ident}` do not match the \
                         trait declaration"
                    ),
                    format!("lifetimes do not match {kind} in trait"),
                    self.error_level,
                )
                .with_detail(
                    &generics_span(&declared_sig.generics, &declared_sig.ident),
                    format!("lifetimes in impl do not match this {kind} in trait")
                )
            );
        }

        // The declaration, in terms of the `impl` and of the parameters of the method that
        // implements it.
        let mut mapping = self.mapping.clone();
        let positional = |is_kind: ParameterKindTest| {
            declared_params
                .iter()
                .filter(move |param| is_kind(param))
                .zip(
                    implemented_params
                        .iter()
                        .filter(move |param| is_kind(param)),
                )
        };
        let lifetimes_match = positional(Parameter::is_lifetime).count()
            == declared_params
                .iter()
                .filter(|param| param.is_lifetime())
                .count()
                .max(
                    implemented_params
                        .iter()
                        .filter(|param| param.is_lifetime())
                        .count(),
                );
        for (from, to) in positional(Parameter::is_type).chain(positional(Parameter::is_const)) {
            mapping.insert_param_mapping(from.clone(), to.to_value());
        }
        if lifetimes_match {
            for (from, to) in positional(Parameter::is_lifetime) {
                mapping.insert_param_mapping(from.clone(), to.to_value());
            }
        }

        let identity = ParamMapping::new();
        let knowns = implemented_fn.knowns();
        let substitution =
            SubstitutionContext::new(self.context, &mapping, knowns, ErrorLevel::Minimal);
        let normalization =
            SubstitutionContext::new(self.context, &identity, knowns, ErrorLevel::Minimal);
        let (Ok(expected), Ok(found)) = (
            declared_fn.fn_type().substitute_params(substitution),
            implemented_fn.fn_type().substitute_params(normalization),
        ) else {
            // Something in the signature is beyond what can be resolved: nothing to compare.
            tracing::trace!("cannot compare signatures of `{ident}`");
            return Ok(());
        };

        let type_mismatch = |expected: &dyn Display,
                             found: &dyn Display,
                             implemented_span: &Span,
                             declared_span: &Span| {
            Error::new(
                ErrorId::TraitItemTypeMismatch,
                implemented_span,
                format!(
                    "method `{ident}` has an incompatible type for trait: expected `{expected}`, \
                     found `{found}`"
                ),
                "incompatible type",
                self.error_level,
            )
            .with_detail(declared_span, "type in trait")
        };
        if found.is_unsafe() != expected.is_unsafe() {
            bail!(type_mismatch(
                &expected,
                &found,
                ident.span(),
                declared_sig.ident.span(),
            ));
        }
        for (index, (expected, found)) in expected
            .arguments()
            .iter()
            .zip(found.arguments())
            .enumerate()
        {
            if differs(expected, found) {
                bail!(type_mismatch(
                    expected,
                    found,
                    &input_span(implemented_sig, index),
                    &input_span(declared_sig, index),
                ));
            }
        }
        if differs(expected.return_type(), found.return_type()) {
            bail!(type_mismatch(
                expected.return_type(),
                found.return_type(),
                &output_span(implemented_sig),
                &output_span(declared_sig),
            ));
        }

        // The method may ask for no more than its declaration does.
        let Ok(allowed) = declared_fn
            .params()
            .bounds()
            .substitute_unverified(substitution)
        else {
            return Ok(());
        };
        let allowed = allowed.into_knowns().with(self.knowns.clone());
        for bound in implemented_fn.params().bounds().items() {
            if let Some((requirement, span)) = self.unmet_requirement(bound, &allowed) {
                bail!(
                    Error::new(
                        ErrorId::StricterImplRequirements,
                        &span,
                        format!(
                            "impl has stricter requirements than trait: extra requirement \
                             `{requirement}`"
                        ),
                        "impl has extra requirement",
                        self.error_level,
                    )
                    .with_detail(
                        &declared_sig.ident,
                        format!("definition of `{ident}` from trait")
                    )
                );
            }
        }
        Ok(())
    }

    fn check_const(
        &self,
        declared: &ConstDefinition,
        declared_syn: &syn::TraitItemConst,
        implemented: &ConstDefinition,
        implemented_syn: &syn::ImplItemConst,
    ) -> Result<()> {
        let identity = ParamMapping::new();
        let (Ok(expected), Ok(found)) = (
            declared.type_().substitute_params(SubstitutionContext::new(
                self.context,
                self.mapping,
                self.knowns,
                ErrorLevel::Minimal,
            )),
            implemented
                .type_()
                .substitute_params(SubstitutionContext::new(
                    self.context,
                    &identity,
                    self.knowns,
                    ErrorLevel::Minimal,
                )),
        ) else {
            return Ok(());
        };
        if differs(&expected, &found) {
            bail!(
                Error::new(
                    ErrorId::TraitItemTypeMismatch,
                    &implemented_syn.ty,
                    format!(
                        "implemented const `{}` has an incompatible type for trait: expected \
                         `{expected}`, found `{found}`",
                        implemented_syn.ident
                    ),
                    "incompatible type",
                    self.error_level,
                )
                .with_detail(&declared_syn.ty, "type in trait")
            );
        }
        Ok(())
    }

    /// The generic parameters of an item against those of its declaration: as many type
    /// and const parameters, in the same order, and an `impl Trait` argument wherever the
    /// declaration has one.
    fn check_generics(
        &self,
        kind: &str,
        ident: &Ident,
        declared: &[Parameter],
        declared_span: &Span,
        implemented: &[Parameter],
        implemented_span: &Span,
    ) -> Result<()> {
        let kinds: [(&str, ParameterKindTest); 2] =
            [("type", Parameter::is_type), ("const", Parameter::is_const)];
        for (name, is_kind) in kinds {
            let declared_count = declared.iter().filter(|param| is_kind(param)).count();
            let implemented_count = implemented.iter().filter(|param| is_kind(param)).count();
            if declared_count != implemented_count {
                let what = format!("{name} parameter");
                bail!(
                    Error::new(
                        ErrorId::TraitItemGenericsMismatch,
                        implemented_span,
                        format!(
                            "{kind} `{ident}` has {} but its trait declaration has {}",
                            counted(implemented_count, &what),
                            counted(declared_count, &what),
                        ),
                        format!("found {}", counted(implemented_count, &what)),
                        self.error_level,
                    )
                    .with_detail(
                        declared_span,
                        format!("expected {}", counted(declared_count, &what))
                    )
                );
            }
        }
        for (declared, implemented) in
            without_lifetimes(declared).zip(without_lifetimes(implemented))
        {
            if declared.is_type() != implemented.is_type() {
                bail!(
                    Error::new(
                        ErrorId::TraitItemGenericsMismatch,
                        implemented.ident(),
                        format!(
                            "{kind} `{ident}` has an incompatible generic parameter for trait \
                             `{}`",
                            self.trait_.ident()
                        ),
                        format!(
                            "expected {} parameter, found {} parameter",
                            declared.kind_for_error(),
                            implemented.kind_for_error()
                        ),
                        self.error_level,
                    )
                    .with_detail(declared.ident(), "parameter in trait")
                );
            }
            let declared_impl_trait = is_impl_trait_param(declared.ident());
            if declared_impl_trait != is_impl_trait_param(implemented.ident()) {
                let (expected, found) = if declared_impl_trait {
                    ("`impl Trait`", "generic parameter")
                } else {
                    ("generic parameter", "`impl Trait`")
                };
                bail!(
                    Error::new(
                        ErrorId::TraitItemGenericsMismatch,
                        implemented.ident(),
                        format!("{kind} `{ident}` has incompatible signature for trait"),
                        format!("expected {expected}, found {found}"),
                        self.error_level,
                    )
                    .with_detail(declared.ident(), "declaration in trait here")
                );
            }
        }
        Ok(())
    }

    /// The associated types of the `impl` against the bounds their declarations carry:
    /// `type A = N;` for `type A: Copy;` needs `N: Copy`. Run once every associated type
    /// of the `impl` is in place.
    pub fn check_associated_type_bounds(
        &self,
        item_impl: &syn::ItemImpl,
        associated_types: &[(Ident, Type)],
    ) -> Result<()> {
        let Ok(declared_bounds) = self.trait_.item_bounds(self.context, ErrorLevel::Minimal) else {
            return Ok(());
        };
        let mapping = with_associated_types(self.mapping, self.trait_, associated_types);
        let substitution =
            SubstitutionContext::new(self.context, &mapping, self.knowns, ErrorLevel::Minimal);
        let Ok(bounds) = declared_bounds.substitute_unverified(substitution) else {
            return Ok(());
        };
        for (declared, bound) in declared_bounds.items().iter().zip(bounds.items()) {
            let Some((requirement, _)) = self.unmet_requirement(bound, self.knowns) else {
                continue;
            };
            // The associated type the bound is declared on, where the `impl` defines it.
            let written = match declared {
                Bound::Type {
                    type_: Type::AssociatedType(projection),
                    ..
                } => item_impl.items.iter().find_map(|item| match item {
                    syn::ImplItem::Type(item) => {
                        if item.ident == *projection.ident() {
                            Some(item.ty.span().into_owned())
                        } else {
                            None
                        }
                    }
                    _ => None,
                }),
                _ => None,
            };
            let span = written.unwrap_or_else(|| item_impl.impl_token.span().into_owned());
            bail!(
                Error::new(
                    ErrorId::TraitBoundNotSatisfied,
                    &span,
                    format!("the trait bound `{requirement}` is not satisfied"),
                    "unsatisfied trait bound",
                    self.error_level,
                )
                .with_detail(
                    &bound_span(declared),
                    format!("required by this bound in trait `{}`", self.trait_.ident())
                )
            );
        }
        Ok(())
    }

    /// What the trait itself requires of its implementors -- its supertraits, most
    /// commonly -- as `required` states it for this `impl`.
    pub fn check_trait_bounds(&self, required: &Bounds, item_impl: &syn::ItemImpl) -> Result<()> {
        for bound in required.items() {
            let Some((requirement, _)) = self.unmet_requirement(bound, self.knowns) else {
                continue;
            };
            let span = match &item_impl.trait_ {
                Some((path, _)) => path.span().into_owned(),
                None => item_impl.impl_token.span().into_owned(),
            };
            bail!(
                Error::new(
                    ErrorId::TraitBoundNotSatisfied,
                    &span,
                    format!("the trait bound `{requirement}` is not satisfied"),
                    "unsatisfied trait bound",
                    self.error_level,
                )
                .with_detail(
                    &bound_span(bound),
                    format!("required by this bound in trait `{}`", self.trait_.ident())
                )
            );
        }
        Ok(())
    }

    /// The first part of `bound` that does not follow from `knowns`, as a diagnostic names
    /// it, and where the bound is written. `None` if all of it holds.
    ///
    /// Only what is shown not to hold counts: a question that cannot be answered is left
    /// open, and a lifetime bound is the borrow checker's to decide.
    fn unmet_requirement(&self, bound: &Bound, knowns: &Knowns) -> Option<(String, Span)> {
        match bound {
            Bound::Type {
                type_,
                requirements,
                span,
            } => {
                // A projection left in the type is one that could not be worked out.
                if has_projection(type_) {
                    return None;
                }
                requirements
                    .iter()
                    .filter_map(|requirement| requirement.as_trait())
                    .find(|trait_instance| !self.holds(type_, trait_instance, knowns))
                    .map(|trait_instance| (format!("{type_}: {trait_instance}"), span.clone()))
            }
            Bound::AssociatedType {
                projection,
                value,
                span,
            } => {
                let identity = ParamMapping::new();
                let substitution =
                    SubstitutionContext::new(self.context, &identity, knowns, ErrorLevel::Minimal);
                let resolved = Type::from(projection.clone())
                    .substitute_params(substitution)
                    .ok()?;
                let value = value.substitute_params(substitution).ok()?;
                if same_type(&resolved, &value)
                    || has_projection(&value)
                    || has_projection(&resolved)
                {
                    return None;
                }
                Some((format!("{projection} == {value}"), span.clone()))
            }
            Bound::Region { .. } => None,
        }
    }

    fn holds(&self, type_: &Type, trait_instance: &TraitInstance, knowns: &Knowns) -> bool {
        if knowns.trait_impls(type_).contains(trait_instance) {
            return true;
        }
        // An auto trait holds by the shape of the type unless something opts out of it,
        // which no impl search answers.
        if trait_instance
            .trait_()
            .syn_item()
            .modifiers
            .auto_token
            .is_some()
        {
            return true;
        }
        let identity = ParamMapping::new();
        let substitution =
            SubstitutionContext::new(self.context, &identity, knowns, ErrorLevel::Minimal);
        match verify_builtin_bound(substitution, type_, trait_instance, &Span::call_site()) {
            Ok(true) => return true,
            Ok(false) => {}
            Err(_) => return false,
        }
        // A search that could not be carried out leaves the question open.
        !matches!(
            self.context
                .find_trait_impl(type_, trait_instance.into(), knowns, ErrorLevel::Minimal),
            Ok(None)
        )
    }
}

/// `mapping`, which says what `Self` and the parameters of `trait_` are for an `impl`, with
/// what the `impl` makes of the associated types of the trait: `<Self as Trait>::Name` in a
/// declaration is the type the `impl` defines by that name.
pub fn with_associated_types(
    mapping: &ParamMapping,
    trait_: &TraitItem,
    associated_types: &[(Ident, Type)],
) -> ParamMapping {
    let self_type = Type::Parameter(trait_.self_param().clone());
    let trait_instance = TraitInstance::new(
        trait_.clone(),
        trait_
            .explicit_params()
            .iter()
            .map(|param| param.to_value())
            .collect(),
    );
    let mut mapping = mapping.clone();
    for (ident, type_) in associated_types {
        mapping.insert_type_mapping(
            UnresolvedAssociatedType::new(self_type.clone(), trait_instance.clone(), ident.clone())
                .into(),
            type_.clone(),
        );
    }
    mapping
}

/// Whether the two types are the same, lifetimes aside.
fn same_type(first: &Type, second: &Type) -> bool {
    first == second || Matcher::for_params(&[]).unify(first, second)
}

/// Whether the two types are shown to be different, lifetimes aside. A projection left in
/// one of them is a type that could not be worked out, which shows nothing.
fn differs(first: &Type, second: &Type) -> bool {
    !same_type(first, second) && !has_projection(first) && !has_projection(second)
}

fn has_projection(type_: &Type) -> bool {
    type_
        .all_inner_types()
        .any(|type_| type_.is_associated_type())
}

fn bound_span(bound: &Bound) -> Span {
    match bound {
        Bound::Type { span, .. }
        | Bound::AssociatedType { span, .. }
        | Bound::Region { span, .. } => span.clone(),
    }
}

fn without_lifetimes(params: &[Parameter]) -> impl Iterator<Item = &Parameter> {
    params.iter().filter(|param| !param.is_lifetime())
}

/// `count` of `what`, in the plural unless there is one: "2 parameters".
fn counted(count: usize, what: &str) -> String {
    format!("{count} {what}{}", if count == 1 { "" } else { "s" })
}

fn receiver(signature: &syn::Signature) -> Option<&syn::Receiver> {
    match signature.inputs.first() {
        Some(syn::FnArg::Receiver(receiver)) => Some(receiver),
        Some(syn::FnArg::Typed(_)) | None => None,
    }
}

/// The receiver as a diagnostic names it: `self`, `&self` or `&mut self`.
fn receiver_for_error(receiver: &syn::Receiver) -> &'static str {
    match &receiver.kind {
        syn::ReceiverKind::Reference(_, _, mutability) => {
            if mutability.is_some() {
                "&mut self"
            } else {
                "&self"
            }
        }
        _ => "self",
    }
}

/// Where the generic parameters of an item are written, or its name if it has none.
fn generics_span(generics: &syn::Generics, ident: &Ident) -> Span {
    if generics.params.is_empty() {
        ident.span().clone()
    } else {
        generics.params.span().into_owned()
    }
}

/// Where the arguments of a function are written, or its name if it has none.
fn inputs_span(signature: &syn::Signature) -> Span {
    if signature.inputs.is_empty() {
        signature.ident.span().clone()
    } else {
        signature.inputs.span().into_owned()
    }
}

/// Where the type of the `index`-th argument is written.
fn input_span(signature: &syn::Signature, index: usize) -> Span {
    match signature.inputs.iter().nth(index) {
        Some(syn::FnArg::Typed(argument)) => argument.ty.span().into_owned(),
        Some(syn::FnArg::Receiver(receiver)) => receiver.span().into_owned(),
        None => signature.ident.span().clone(),
    }
}

/// Where the return type is written, or the name of the function if it is not.
fn output_span(signature: &syn::Signature) -> Span {
    match &signature.output {
        syn::ReturnType::Type(_, type_) => type_.span().into_owned(),
        syn::ReturnType::Default => signature.ident.span().clone(),
    }
}

/// How many of the lifetime parameters of `signature` are early-bound: fixed where the
/// function is named rather than where it is called. Those are the ones that a bound or a
/// `where` clause mentions, and the ones that no argument type does.
fn early_bound_lifetimes(signature: &syn::Signature) -> usize {
    let generics = &signature.generics;
    let mut constraints = TokenStream::new();
    for param in &generics.params {
        match param {
            syn::GenericParam::Lifetime(param) => param.bounds.to_tokens(&mut constraints),
            syn::GenericParam::Type(param) => param.bounds.to_tokens(&mut constraints),
            syn::GenericParam::Const(_) => {}
        }
    }
    generics.where_clause.to_tokens(&mut constraints);
    let inputs = signature.inputs.to_token_stream();
    generics
        .lifetimes()
        .filter(|param| {
            let ident = &param.lifetime.ident;
            !param.bounds.is_empty()
                || mentions_lifetime(constraints.clone(), ident)
                || !mentions_lifetime(inputs.clone(), ident)
        })
        .count()
}

/// Whether the lifetime named `ident` is anywhere in `tokens`.
fn mentions_lifetime(tokens: TokenStream, ident: &Ident) -> bool {
    let mut after_quote = false;
    for token in tokens {
        match token {
            TokenTree::Group(group) => {
                if mentions_lifetime(group.stream(), ident) {
                    return true;
                }
                after_quote = false;
            }
            TokenTree::Punct(punct) => after_quote = punct.as_char() == '\'',
            TokenTree::Ident(found) => {
                if after_quote && found == *ident {
                    return true;
                }
                after_quote = false;
            }
            TokenTree::Literal(_) => after_quote = false,
        }
    }
    false
}
