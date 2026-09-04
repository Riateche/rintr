use {
    crate::{
        ScopePath, bail,
        definitions::TypeParameter,
        error::{Error, ErrorId, ErrorLevel, Result, unsupported},
        path_resolver::{PathContext, resolve_path_as_type},
        scopes::Definitions,
        type_::{PointerType, RefType, TupleType, Type},
    },
    indexmap::IndexMap,
    proc_macro2::Span,
};

pub fn syn_type_to_type(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    type_: &syn::Type,
    path_context: PathContext,
    error_level: ErrorLevel,
) -> Result<Type> {
    match type_ {
        syn::Type::Path(path) => resolve_path_as_type(
            context,
            scope_path,
            path.qself.as_ref(),
            &path.path,
            path_context,
            error_level,
        ),
        syn::Type::Slice(slice) => {
            let item =
                syn_type_to_type(context, scope_path, &slice.elem, path_context, error_level)?;
            Ok(Type::new_slice(item))
        }
        syn::Type::Tuple(tuple) => {
            let fields = tuple
                .elems
                .iter()
                .map(|elem| syn_type_to_type(context, scope_path, elem, path_context, error_level))
                .collect::<Result<Vec<_>>>()?;
            Ok(TupleType::new(fields).into())
        }
        // `(T)` is a parenthesized type rather than a one-element tuple -- which is
        // `(T,)` -- so it is just the inner type.
        syn::Type::Paren(paren) => {
            syn_type_to_type(context, scope_path, &paren.elem, path_context, error_level)
        }
        syn::Type::Reference(reference) => {
            let target = syn_type_to_type(
                context,
                scope_path,
                &reference.elem,
                path_context,
                error_level,
            )?;
            Ok(RefType::new(target, reference.mutability.is_some()).into())
        }
        syn::Type::Ptr(type_) => {
            let target =
                syn_type_to_type(context, scope_path, &type_.elem, path_context, error_level)?;
            Ok(PointerType::new(target, type_.mutability.is_some()).into())
        }
        syn::Type::Never(_) => Ok(Type::Never),
        syn::Type::Infer(_) => Ok(Type::Infer),
        _ => Err(unsupported(type_, format!("type {type_:?}"), error_level)),
    }
}

pub fn syn_return_type_to_type(
    context: Definitions<'_>,
    scope_path: &ScopePath,
    output: &syn::ReturnType,
    error_level: ErrorLevel,
) -> Result<Type> {
    match output {
        syn::ReturnType::Default => Ok(Type::UNIT),
        syn::ReturnType::Type(_, ty) => {
            syn_type_to_type(context, scope_path, ty, PathContext::Regular, error_level)
        }
    }
}

#[allow(dead_code)]
fn type_has_generics(type_: &syn::Type) -> bool {
    match type_ {
        syn::Type::Array(t) => type_has_generics(&t.elem),
        syn::Type::BareFn(t) => t
            .inputs
            .iter()
            .map(|arg| &arg.ty)
            .chain(match &t.output {
                syn::ReturnType::Default => None,
                syn::ReturnType::Type(_, t) => Some(&**t),
            })
            .any(type_has_generics),
        syn::Type::Group(t) => type_has_generics(&t.elem),
        syn::Type::Paren(t) => type_has_generics(&t.elem),
        syn::Type::Path(t) => t.path.segments.iter().any(|s| !s.arguments.is_empty()),
        syn::Type::Ptr(t) => type_has_generics(&t.elem),
        syn::Type::Reference(t) => type_has_generics(&t.elem),
        syn::Type::Slice(t) => type_has_generics(&t.elem),
        syn::Type::Tuple(t) => t.elems.iter().any(type_has_generics),
        syn::Type::ImplTrait(_)
        | syn::Type::Infer(_)
        | syn::Type::Macro(_)
        | syn::Type::Never(_)
        | syn::Type::TraitObject(_)
        | syn::Type::Verbatim(_) => false,
        _ => false,
    }
}

#[derive(Debug, Clone)]
pub struct InferencePoint {
    pub expected_type: Type,
    pub provided_type: Type,
    pub span: Span,
}

pub fn infer_generic_params(
    points: &[InferencePoint],
    error_level: ErrorLevel,
) -> Result<IndexMap<Type, Type>> {
    tracing::trace!("infer_generic_params: {points:?}");
    let mut inferred = IndexMap::<Type, Type>::new();
    for point in points {
        infer_generic_params_from_item(
            &point.expected_type,
            &point.span,
            &point.provided_type,
            &mut inferred,
            error_level,
        )?;
    }
    tracing::trace!("infer_generic_params inferred: {inferred:?}");
    Ok(inferred)
}

fn infer_generic_params_from_item(
    expected: &Type,
    provided_span: &Span,
    provided: &Type,
    out: &mut IndexMap<Type, Type>,
    error_level: ErrorLevel,
) -> Result<()> {
    if expected == provided {
        return Ok(());
    }

    match (expected, provided) {
        (expected, Type::GenericParameter(provided_param)) => {
            infer_generic_params_from_param_and_other(
                provided_span,
                provided_param,
                expected,
                out,
                error_level,
            )?;
        }
        (Type::GenericParameter(expected_param), provided) => {
            infer_generic_params_from_param_and_other(
                provided_span,
                expected_param,
                provided,
                out,
                error_level,
            )?;
        }
        (Type::Tuple(expected), Type::Tuple(provided)) => {
            if expected.fields().len() == provided.fields().len() {
                for (expected, provided) in expected.fields().iter().zip(provided.fields()) {
                    infer_generic_params_from_item(
                        expected,
                        provided_span,
                        provided,
                        out,
                        error_level,
                    )?;
                }
            }
        }
        (Type::Enum(expected), Type::Enum(provided)) => {
            if expected.enum_scope_path() == provided.enum_scope_path()
                && expected.generics().len() == provided.generics().len()
            {
                for (expected, provided) in expected.generics().iter().zip(provided.generics()) {
                    infer_generic_params_from_item(
                        expected,
                        provided_span,
                        provided,
                        out,
                        error_level,
                    )?;
                }
            }
        }
        (Type::Struct(expected), Type::Struct(provided)) => {
            if expected.struct_scope_path() == provided.struct_scope_path()
                && expected.generics().len() == provided.generics().len()
            {
                for (expected, provided) in expected.generics().iter().zip(provided.generics()) {
                    infer_generic_params_from_item(
                        expected,
                        provided_span,
                        provided,
                        out,
                        error_level,
                    )?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn infer_generic_params_from_param_and_other(
    provided_span: &Span,
    param: &TypeParameter,
    other: &Type,
    out: &mut IndexMap<Type, Type>,
    error_level: ErrorLevel,
) -> Result<()> {
    match out.entry(Type::GenericParameter(param.clone())) {
        indexmap::map::Entry::Vacant(entry) => {
            entry.insert(other.clone());
        }
        indexmap::map::Entry::Occupied(entry) => {
            if entry.get() != other {
                bail!(Error::new(
                    ErrorId::TypeMismatch,
                    provided_span,
                    format!(
                        "type mismatch: expected `{}`, provided `{}`",
                        entry.get(),
                        other
                    ),
                    "type mismatch",
                    error_level,
                ));
            }
        }
    }

    Ok(())
}
