use {
    crate::{
        bail,
        definitions::{ImplItemDefinition, TraitInstance},
        error::{
            Context, Error, ErrorDetail, ErrorId, ErrorLevel, Result, VecErrorDetailExt,
            WithErrSpan,
        },
        namespace::NamespaceKind,
        packages::{AssociatedItemQuery, Definitions, TraitRequest},
        path_resolver::{
            errors::unresolved_name_error,
            keywords::enclosing_trait_impl,
            types::{ResolutionPos, ResolvedPath, SegmentContext},
        },
        type_::{Type, UnresolvedAssociatedType},
    },
    syn::spanned::Spanned,
};

// Looks for items on the current type.
pub fn lookup_type_associated_item(
    ctx: &mut SegmentContext<'_>,
    pos: &ResolutionPos,
) -> Result<ResolvedPath> {
    let error_level = ctx.error_level;
    let mut error_details = Vec::new();

    // No `Definitions` means this resolution may not reach impls -- import and visibility
    // resolution. That used to be a `PathContext::Regular` check.
    if !ctx.is_first_segment
        && let Some(definitions) = ctx.interpreter.definitions()
        && let Some(type_) = pos.type_(ctx)?
    {
        // Inside a trait impl, `Self::X` names the implemented trait's `X` when it
        // declares one. Any other path on the self type sees only the bounds the impl
        // declares: in `impl<I: Iterator> IntoIterator for I`, `I::Item` is `Iterator`'s,
        // since `I: IntoIterator` holds only by the impl itself.
        let impl_trait = enclosing_trait_impl(definitions, ctx.original_scope_path)?
            .filter(|impl_| impl_.self_type() == &type_)
            .map(|impl_| impl_.trait_instance().clone());
        let refers_to_item_of_trait_being_implemented = ctx.previous_segment_is_self_type
            && impl_trait.as_ref().is_some_and(|trait_| {
                trait_
                    .trait_()
                    .items()
                    .iter()
                    .any(|item| item.ident == ctx.segment.ident)
            });
        let declared_knowns;
        let (knowns, trait_) = if let Some(trait_) = &impl_trait {
            if refers_to_item_of_trait_being_implemented {
                (ctx.knowns, Some(trait_.into()))
            } else {
                declared_knowns = ctx.knowns.without_trait_impl(&type_, trait_);
                (&declared_knowns, None)
            }
        } else {
            (ctx.knowns, None)
        };
        let mut query = AssociatedItemQuery {
            ctx: definitions,
            self_type: &type_,
            ident: &ctx.segment.ident,
            only_methods_with_receiver: false,
            only_trait_items: false,
            only_in_scope: true,
            from_scope_path: ctx.original_scope_path,
            knowns,
            unknown_factory: ctx.parse.unknown_factory.as_deref_mut(),
            error_level,
            namespace: Some(ctx.segment_namespace),
            trait_,
        };
        match definitions.associated_item(&mut query) {
            Ok(impl_item) => return Ok(ResolvedPath::ImplItem(impl_item)),
            Err(err) => {
                error_details.add_details_filtering_first(
                    ctx.error_level,
                    &err,
                    ErrorId::AssociatedItemNotFound,
                );
            }
        }
    }

    bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
}

// Looks for items on the current type.
pub fn lookup_trait_item(
    ctx: &mut SegmentContext<'_>,
    pos: &ResolutionPos,
) -> Result<ResolvedPath> {
    let error_level = ctx.error_level;
    let mut error_details = Vec::new();

    // As above: no `Definitions`, no impl lookup.
    if !ctx.is_first_segment
        && let Some(definitions) = ctx.interpreter.definitions()
        && let Some(trait_instance) = pos.trait_(ctx)?
        && trait_instance
            .trait_()
            .items()
            .iter()
            .any(|item| item.ident == ctx.segment.ident)
    {
        if let Some(qself_type) = ctx.qself_type {
            // `<T as Trait>::Assoc` where `T` is still generic: which impl applies is not
            // knowable until the call site substitutes it, so the path resolves to the
            // projection itself and `Type::substitute_params` finishes the job later.
            if ctx.segment_namespace == NamespaceKind::Type && qself_type.has_params() {
                return Ok(ResolvedPath::Type(
                    UnresolvedAssociatedType::new(
                        qself_type.clone(),
                        trait_instance,
                        ctx.segment.ident.clone(),
                    )
                    .into(),
                ));
            }
            // `<T as Trait>::item` for a value, where a bound in scope proves `T: Trait`. The
            // bound is what names the item, and the impl is picked once `T` is substituted
            // -- the same as `x.item()` does. Searching the impls first would let a blanket
            // `impl<F: FnPtr> Debug for F` claim `T` with its own bound taken on faith, and
            // instantiating it with a `T` that is no `FnPtr` would then fail.
            if qself_type.has_params()
                && ctx
                    .knowns
                    .trait_impls(qself_type)
                    .iter()
                    .any(|known| TraitRequest::from(&trait_instance).matches(known))
                && let Ok(item) = bound_item(ctx, definitions, qself_type, &trait_instance, false)
            {
                return Ok(ResolvedPath::ImplItem(item));
            }
            // Fully qualified path with known self type, e.g. `<u32 as Add>::add`.
            tracing::trace!(
                "segment lookup in trait {} for type {}",
                trait_instance.trait_().ident(),
                qself_type
            );
            let impl_ = definitions
                .trait_impl(
                    qself_type,
                    (&trait_instance).into(),
                    ctx.knowns,
                    error_level,
                )
                .or_err_span(&ctx.segment.span())
                .map_err(|err| {
                    if err.id() == ErrorId::ConflictingTraitImpl {
                        err
                    } else {
                        Error::new(
                            ErrorId::MissingTraitImpl,
                            &ctx.qself_span(),
                            format!(
                                "{} is not implemented for {}",
                                trait_instance.description_for_error(),
                                qself_type.description_for_error(),
                            ),
                            "missing trait implementation",
                            error_level,
                        )
                        .with_details(err.details_filtering_first(ErrorId::MissingTraitImpl))
                    }
                });
            // `<T as Trait>::item` for a value, where `T` is still generic and no impl
            // covers a parameter -- a blanket impl does, which is why this comes second.
            // The type namespace defers to substitution further up, but a value has to
            // resolve to something callable now, and the bound that proves `T: Trait` is
            // what names it: the item `T::item` would find, with the trait written down
            // rather than searched for.
            //
            // Several impls fitting a generic `T` is a different situation: no single impl
            // provides the item yet, but which one does is decided once `T` is known, so the
            // path names the trait's own declaration and instantiation picks the impl. Only a
            // conflict says that much -- an impl that is missing must stay an error.
            let impl_ = match impl_ {
                Ok(impl_) => impl_,
                Err(err) => {
                    if qself_type.has_params() {
                        let item = bound_item(
                            ctx,
                            definitions,
                            qself_type,
                            &trait_instance,
                            err.id() == ErrorId::ConflictingTraitImpl,
                        );
                        if let Ok(item) = item {
                            return Ok(ResolvedPath::ImplItem(item));
                        }
                    }
                    return Err(err);
                }
            };
            let item = impl_
                .item(&ctx.segment.ident)
                .context(ctx.error_level, "missing expected item")?;
            if item.namespace() == ctx.segment_namespace {
                return Ok(ResolvedPath::ImplItem(item.clone()));
            } else if error_level == ErrorLevel::Detailed {
                error_details.push(ErrorDetail::new(
                    ErrorId::UnresolvedName,
                    item.ident(),
                    format!(
                        "expected {}, provided {}",
                        ctx.segment_namespace.text_for_error(),
                        item.description_for_error()
                    ),
                    None,
                    error_level,
                ));
            }
        } else {
            // `Trait::method(receiver, ..)` -- no `Self` named, so the path resolves to the
            // trait's own declaration. `Self` and the trait's parameters are returned as `Type::Infer`.
            let definition = trait_instance.definition(definitions, ctx.knowns, error_level)?;
            let item = definition.item(&ctx.segment.ident)?;
            if item.namespace() == ctx.segment_namespace {
                return Ok(ResolvedPath::ImplItem(item.clone()));
            } else if error_level == ErrorLevel::Detailed {
                error_details.push(ErrorDetail::new(
                    ErrorId::UnresolvedName,
                    item.ident(),
                    format!(
                        "expected {}, provided {}",
                        ctx.segment_namespace.text_for_error(),
                        item.description_for_error()
                    ),
                    None,
                    error_level,
                ));
            }
        }
    }

    bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
}

/// `<T as Trait>::item` for a generic `T`, resolved through what is known about `T` rather
/// than through one impl: the bound in scope that proves `T: Trait`, or -- when
/// `declared` -- the trait's own declaration, for a `T` that several impls fit.
fn bound_item(
    ctx: &mut SegmentContext<'_>,
    definitions: Definitions<'_>,
    qself_type: &Type,
    trait_instance: &TraitInstance,
    declared: bool,
) -> Result<ImplItemDefinition> {
    let mut query = AssociatedItemQuery {
        ctx: definitions,
        self_type: qself_type,
        ident: &ctx.segment.ident,
        only_methods_with_receiver: false,
        only_trait_items: false,
        only_in_scope: true,
        from_scope_path: ctx.original_scope_path,
        knowns: ctx.knowns,
        unknown_factory: ctx.parse.unknown_factory.as_deref_mut(),
        error_level: ctx.error_level,
        namespace: Some(ctx.segment_namespace),
        trait_: Some(trait_instance.into()),
    };
    if declared {
        definitions.trait_declared_item(&mut query, trait_instance)
    } else {
        definitions.associated_item(&mut query)
    }
}
