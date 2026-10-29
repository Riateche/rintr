use crate::{
    ScopePath,
    definitions::{Knowns, evaluate_const_param_expr},
    error::{ErrorLevel, Result, unsupported},
    packages::Definitions,
    path_resolver::{PathContext, ResolutionContext},
    type_::{ArrayType, FnType, PointerType, RefType, TupleType, Type},
    type_check::UnknownFactory,
};

pub fn syn_type_to_type(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    type_: &syn::Type,
    path_context: PathContext,
    knowns: &Knowns,
    mut unknown_factory: Option<&mut UnknownFactory>,
    error_level: ErrorLevel,
) -> Result<Type> {
    match type_ {
        syn::Type::Path(path) => ResolutionContext {
            definitions: context,
            scope_path,
            knowns,
            error_level,
        }
        .resolve_path_as_type(
            path.qself.as_ref(),
            &path.path,
            path_context,
            unknown_factory,
        ),
        syn::Type::Slice(slice) => {
            let item = syn_type_to_type(
                context,
                scope_path,
                &slice.elem,
                path_context,
                knowns,
                unknown_factory,
                error_level,
            )?;
            Ok(Type::new_slice(item))
        }
        syn::Type::Array(array) => {
            let item = syn_type_to_type(
                context,
                scope_path,
                &array.elem,
                path_context,
                knowns,
                unknown_factory,
                error_level,
            )?;
            let length = evaluate_const_param_expr(
                context,
                scope_path,
                &array.len,
                &Type::USIZE,
                knowns,
                error_level,
            )?;
            Ok(ArrayType::new(item, length).into())
        }
        syn::Type::Tuple(tuple) => {
            let fields = tuple
                .elems
                .iter()
                .map(|elem| {
                    syn_type_to_type(
                        context,
                        scope_path,
                        elem,
                        path_context,
                        knowns,
                        unknown_factory.as_deref_mut(),
                        error_level,
                    )
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(TupleType::new(fields).into())
        }
        // `(T)` is a parenthesized type rather than a one-element tuple -- which is
        // `(T,)` -- so it is just the inner type.
        syn::Type::Paren(paren) => syn_type_to_type(
            context,
            scope_path,
            &paren.elem,
            path_context,
            knowns,
            unknown_factory,
            error_level,
        ),
        syn::Type::Reference(reference) => {
            let target = syn_type_to_type(
                context,
                scope_path,
                &reference.elem,
                path_context,
                knowns,
                unknown_factory,
                error_level,
            )?;
            Ok(RefType::new(target, reference.mutability.is_some()).into())
        }
        syn::Type::Ptr(type_) => {
            let target = syn_type_to_type(
                context,
                scope_path,
                &type_.elem,
                path_context,
                knowns,
                unknown_factory,
                error_level,
            )?;
            Ok(PointerType::new(target, type_.mutability.is_some()).into())
        }
        // A function pointer. `unsafe`, `extern "C"` and a `for<'a>` binder change nothing
        // a `FnType` can hold: the value is an address either way, and calling through it
        // reaches the definition that address names, not this signature. `...` is the one
        // part that cannot be dropped silently -- a variadic takes its arguments outside the
        // signature, so a `FnType` would misdescribe the call.
        syn::Type::BareFn(type_) => {
            if let Some(variadic) = &type_.variadic {
                return Err(unsupported(
                    variadic,
                    "variadic function pointer",
                    error_level,
                ));
            }
            let arguments = type_
                .inputs
                .iter()
                .map(|argument| {
                    syn_type_to_type(
                        context,
                        scope_path,
                        &argument.ty,
                        path_context,
                        knowns,
                        unknown_factory.as_deref_mut(),
                        error_level,
                    )
                })
                .collect::<Result<Vec<_>>>()?;
            let return_type = match &type_.output {
                syn::ReturnType::Default => Type::UNIT,
                syn::ReturnType::Type(_, return_type) => syn_type_to_type(
                    context,
                    scope_path,
                    return_type,
                    path_context,
                    knowns,
                    unknown_factory,
                    error_level,
                )?,
            };
            Ok(FnType::new(arguments, return_type).into())
        }
        syn::Type::Never(_) => Ok(Type::Never),
        syn::Type::Infer(_) => Ok(match unknown_factory {
            Some(unknown_factory) => unknown_factory.create_unknown_type().into(),
            // TODO: disallow
            None => Type::Infer,
        }),
        _ => Err(unsupported(type_, format!("type {type_:?}"), error_level)),
    }
}

pub fn syn_return_type_to_type(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    output: &syn::ReturnType,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<Type> {
    match output {
        syn::ReturnType::Default => Ok(Type::UNIT),
        syn::ReturnType::Type(_, ty) => syn_type_to_type(
            context,
            scope_path,
            ty,
            PathContext::Regular,
            knowns,
            None,
            error_level,
        ),
    }
}
