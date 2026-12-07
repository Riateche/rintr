use {
    crate::{
        bail,
        context::LoadContext,
        definitions::{Elision, InherentImpl, Knowns, TraitImpl},
        error::{Error, ErrorId, ErrorLevel, Result, unsupported},
        path_resolver::PathContext,
        scoped::ImplBlock,
        type_::{TypeParseContext, syn_type_to_type},
    },
    quote::ToTokens,
    std::sync::Arc,
    syn::spanned::Spanned,
};

/// Registers `impl` blocks, skipping the ones we can't parse.
///
/// Walks the blocks [scope initialization](crate::init_scopes) collected, wherever they were
/// declared: an `impl` inside a function body is registered exactly like a top-level one, so
/// what it implements is available throughout the program.
pub fn register_impls(context: &mut LoadContext, impl_blocks: &[ImplBlock]) -> Result<()> {
    for impl_block in impl_blocks {
        register_impl(context, impl_block)?;
    }
    Ok(())
}

fn register_impl(context: &mut LoadContext, impl_block: &ImplBlock) -> Result<()> {
    let impl_scope_path = &impl_block.scope;
    let item_impl = &impl_block.syn;
    let package_id = impl_scope_path.package_id().clone();

    // The header is read once, here. What it leaves out of lifetimes is up to its own
    // rules.
    let mut elision = Elision::for_impl_header();
    let self_type = match syn_type_to_type(
        context.definitions(),
        impl_scope_path,
        &item_impl.self_ty,
        PathContext::Regular,
        // Self type should be parse-able without use of bounds.
        &Knowns::EMPTY,
        &mut TypeParseContext::with_elision(&mut elision),
        ErrorLevel::Minimal,
    ) {
        Ok(t) => t,
        Err(err) => {
            tracing::trace!(
                "skipping impl for unsupported type: {:?} (error: {})",
                &item_impl.self_ty.to_token_stream(),
                err.message()
            );
            context
                .packages
                .add_failed_impl(&package_id, Arc::clone(item_impl), err)?;
            return Ok(());
        }
    };
    check_header_lifetimes(&elision, &item_impl.self_ty)?;
    context.packages.scope_mut(impl_scope_path)?.self_type = Some(self_type.clone());

    if let Some((trait_path, _for)) = &item_impl.trait_ {
        if let Some(negative) = &item_impl.modifiers.polarity {
            context.packages.add_failed_impl(
                &package_id,
                Arc::clone(item_impl),
                unsupported(negative, "negative impl", ErrorLevel::Minimal),
            )?;
            return Ok(());
        }

        match TraitImpl::parse(
            context.definitions(),
            impl_scope_path,
            Arc::clone(item_impl),
            Arc::clone(&impl_block.items),
            self_type,
            &mut elision,
            ErrorLevel::Minimal,
        ) {
            Ok(trait_impl) => {
                check_header_lifetimes(&elision, trait_path)?;
                check_impl_unsafety(item_impl, &trait_impl)?;
                tracing::trace!(
                    "registering impl {} for {}",
                    trait_impl.trait_instance(),
                    trait_impl.self_type()
                );
                context.packages.add_trait_impl(&package_id, trait_impl)?;
            }
            Err(err) => {
                tracing::trace!(
                    "skipping trait impl {} for {} (error: {})",
                    trait_path.to_token_stream(),
                    item_impl.self_ty.to_token_stream(),
                    err.message()
                );
                context
                    .packages
                    .add_failed_impl(&package_id, Arc::clone(item_impl), err)?;
            }
        }
    } else {
        // Not trait impl, just regular impl.
        if let Some(unsafe_token) = &item_impl.unsafety {
            bail!(Error::new(
                ErrorId::UnsafeImplMismatch,
                unsafe_token,
                "inherent impls cannot be unsafe",
                "`unsafe` is not allowed on an inherent impl",
                ErrorLevel::Detailed,
            ));
        }
        match InherentImpl::parse(
            context.definitions(),
            impl_scope_path,
            Arc::clone(item_impl),
            Arc::clone(&impl_block.items),
            self_type,
            ErrorLevel::Minimal,
        ) {
            Ok(impl_) => {
                context.packages.add_impl(&package_id, impl_)?;
            }
            Err(err) => {
                tracing::trace!(
                    "skipping impl for unsupported type: {:?} (error: {})",
                    &item_impl.self_ty.to_token_stream(),
                    err.message()
                );
                context
                    .packages
                    .add_failed_impl(&package_id, Arc::clone(item_impl), err)?;
            }
        }
    }
    Ok(())
}

/// A path in the header of an `impl` cannot leave out the lifetime arguments of what it
/// names: `impl Drop for Wrapper` is an error where `Wrapper` has a lifetime parameter, and
/// `Wrapper<'_>` has to be written. `elision` is what the header was read under, and
/// `written` the part of it that was read last.
///
/// Like [`check_impl_unsafety`], this is an error of the program whether or not the `impl`
/// is ever used.
fn check_header_lifetimes(elision: &Elision, written: &impl Spanned) -> Result<()> {
    if elision.is_required_lifetime_missing() {
        bail!(Error::new(
            ErrorId::ImplicitElidedLifetime,
            written,
            "implicit elided lifetime not allowed here",
            "expected lifetime parameter",
            ErrorLevel::Detailed,
        ));
    }
    Ok(())
}

/// An `unsafe trait` is implemented by an `unsafe impl`, and so is any trait by an `impl`
/// with a `#[may_dangle]` parameter. No other `impl` is unsafe.
///
/// Unlike an `impl` that cannot be parsed, which is set aside until something needs it,
/// this is an error of the program whether or not the `impl` is ever used.
fn check_impl_unsafety(item_impl: &syn::ItemImpl, trait_impl: &TraitImpl) -> Result<()> {
    let trait_ = trait_impl.trait_instance().trait_();
    let may_dangle = trait_impl
        .params()
        .iter()
        .any(|parameter| parameter.may_dangle());
    match (&item_impl.unsafety, &trait_.syn_item().unsafety) {
        (Some(unsafe_token), None) => {
            if may_dangle {
                return Ok(());
            }
            bail!(Error::new(
                ErrorId::UnsafeImplMismatch,
                unsafe_token,
                format!("implementing the trait `{}` is not unsafe", trait_.ident()),
                "`unsafe` is not allowed on an impl of a safe trait",
                ErrorLevel::Detailed,
            ))
        }
        (None, Some(_)) => bail!(Error::new(
            ErrorId::UnsafeImplMismatch,
            &item_impl.impl_token,
            format!(
                "the trait `{}` requires an `unsafe impl` declaration",
                trait_.ident()
            ),
            "this impl of an unsafe trait is not declared `unsafe`",
            ErrorLevel::Detailed,
        )),
        (None, None) => {
            if may_dangle {
                bail!(Error::new(
                    ErrorId::UnsafeImplMismatch,
                    &item_impl.impl_token,
                    "requires an `unsafe impl` declaration due to `#[may_dangle]` attribute",
                    "this impl with a `#[may_dangle]` parameter is not declared `unsafe`",
                    ErrorLevel::Detailed,
                ));
            }
            Ok(())
        }
        (Some(_), Some(_)) => Ok(()),
    }
}
