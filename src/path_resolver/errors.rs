use {
    crate::{
        Context, bail,
        definitions::Parameter,
        error::{Error, ErrorDetail, ErrorId, ErrorLevel, Result},
        namespace::Visibility,
        path_resolver::types::{ResolutionPos, SegmentContext},
    },
    syn::spanned::Spanned,
};

pub fn expected_x_got_y_error(
    error_id: ErrorId,
    expected: &str,
    found: &str,
    path: &syn::Path,
    error_level: ErrorLevel,
) -> Error {
    Error::new(
        error_id,
        path,
        format!("expected {expected}, provided {found}"),
        format!("not a {expected}"),
        error_level,
    )
}

pub fn cannot_descend_into(ctx: &mut SegmentContext<'_>, description: &str) -> Error {
    let Some(next_segment) = ctx.next_segment else {
        return Error::new_spanless(
            ErrorId::Internal,
            "missing next segment",
            ErrorLevel::Detailed,
        );
    };
    Error::new(
        ErrorId::DescendIntoEnumVariant,
        &next_segment.ident,
        format!("cannot find `{}` in {}", next_segment.ident, description,),
        "cannot descend into this path",
        ctx.error_level,
    )
}

pub fn ensure_no_leading_colon(
    path: &syn::Path,
    first_segment: &syn::PathSegment,
    error_level: ErrorLevel,
) -> Result<()> {
    if let Some(leading_colon) = &path.leading_colon {
        let span = leading_colon
            .span()
            .join(first_segment.ident.span())
            .unwrap_or_else(|| first_segment.ident.span().clone());
        bail!(Error::new(
            ErrorId::KeywordInGlobalPath,
            &span,
            format!("global paths cannot start with `{}`", first_segment.ident),
            "invalid path",
            error_level,
        ));
    }
    Ok(())
}

pub fn generics_not_allowed_err(
    segment: &syn::PathSegment,
    what: &str,
    error_level: ErrorLevel,
) -> Error {
    let args_text = match &segment.arguments {
        syn::PathArguments::None => {
            return Error::new(
                ErrorId::Internal,
                segment,
                "unexpected empty path arguments",
                "no arguments here",
                error_level,
            );
        }
        syn::PathArguments::AngleBracketed(args) => {
            let Some(arg) = args.args.first() else {
                return Error::new(
                    ErrorId::Internal,
                    segment,
                    "unexpected empty path arguments",
                    "no arguments here",
                    error_level,
                );
            };
            match arg {
                syn::GenericArgument::Lifetime(_) => "lifetime arguments",
                syn::GenericArgument::Type(_) | syn::GenericArgument::Constraint(_) => {
                    "type arguments"
                }
                syn::GenericArgument::Const(_) => "const arguments",
                syn::GenericArgument::AssocType(_) | syn::GenericArgument::AssocConst(_) => {
                    "associated item constraints"
                }
                _ => "generic arguments1",
            }
        }
        syn::PathArguments::Parenthesized(_) => "type arguments",
    };
    Error::new(
        ErrorId::GenericArgumentsNotAllowed,
        &segment.arguments,
        format!("{args_text} are not allowed on {what}"),
        "not allowed",
        error_level,
    )
}

pub fn ensure_keyword_is_first_segment(
    is_first_segment: bool,
    segment: &syn::PathSegment,
    error_level: ErrorLevel,
) -> Result<()> {
    if !is_first_segment {
        bail!(Error::new(
            ErrorId::KeywordNotAtStartOfPath,
            &segment.ident,
            format!(
                "`{}` in paths can only be used in start position",
                segment.ident
            ),
            "invalid path",
            error_level,
        ));
    }
    Ok(())
}

pub fn unresolved_name_error(pos: &ResolutionPos, ctx: &mut SegmentContext<'_>) -> Error {
    Error::new(
        ErrorId::UnresolvedNameInPath,
        &ctx.segment.ident,
        if ctx.is_first_segment {
            format!("cannot find `{}` in current scope", ctx.segment.ident)
        } else {
            format!(
                "cannot find `{}` in {}",
                ctx.segment.ident,
                pos.description_for_error()
            )
        },
        "not found",
        ctx.error_level,
    )
}

pub fn ensure_visible(
    ctx: &mut SegmentContext<'_>,
    error_details: &mut Vec<ErrorDetail>,
    visibility: &Visibility,
    spanned: &impl Spanned,
    item_description: impl FnOnce() -> String,
) -> bool {
    let is_visible = visibility.is_visible_in(ctx.original_scope_path);
    if !is_visible && ctx.error_level == ErrorLevel::Detailed {
        error_details.push(ErrorDetail::new(
            ErrorId::UnresolvedName,
            spanned,
            format!(
                "{} is unavailable due to visibility specifier",
                item_description()
            ),
            None,
            ctx.error_level,
        ));
    }
    is_visible
}

pub fn ensure_generics_set(
    path: &syn::Path,
    params: &[Parameter],
    description: impl FnOnce() -> String,
    error_level: ErrorLevel,
) -> Result<()> {
    // Lifetime arguments can always be left out.
    let params = params.iter().filter(|g| g.as_lifetime().is_none());
    if params.clone().any(|g| !g.has_default()) {
        let last = path
            .segments
            .last()
            .context(ErrorLevel::Detailed, "empty path")?;
        let min = params.clone().filter(|g| !g.has_default()).count();
        let max = params.count();
        bail!(Error::new(
            ErrorId::MissingGenerics,
            last,
            format!("missing generics for {}", description()),
            if min == max {
                format!(
                    "expected {min} generic argument{}",
                    if min == 1 { "" } else { "s" }
                )
            } else {
                format!("expected from {min} to {max} generic arguments")
            },
            error_level,
        ));
    }
    Ok(())
}
