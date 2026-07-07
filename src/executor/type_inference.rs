use {
    crate::{
        Error, ErrorId, ScopePath,
        context::InterpreterContext,
        definitions::GenericTypeParameter,
        error::unsupported,
        executor::FunctionOrMethod,
        name_resolver::resolve_path_as_type,
        type_::{Type, TypeHint},
        value::ValueBox,
    },
    anyhow::bail,
    indexmap::IndexMap,
    proc_macro2::Span,
    std::borrow::Cow,
    syn::spanned::Spanned,
};

pub fn check_type(
    value: ValueBox,
    type_hint: &TypeHint,
    expr: &impl Spanned,
) -> anyhow::Result<ValueBox> {
    if let TypeHint::Exact(expected_type) = type_hint {
        let value_type = value.type_();
        if value_type != expected_type {
            bail!(Error::new(
                ErrorId::TypeMismatch,
                expr,
                format!(
                    "type mismatch: expected {}, provided {}",
                    expected_type.clone(),
                    value_type
                ),
                "type mismatch",
            ));
        }
    }
    Ok(value)
}

pub fn syn_type_to_type(
    context: &InterpreterContext,
    scope_path: &ScopePath,
    type_: &syn::Type,
) -> anyhow::Result<Type> {
    match type_ {
        syn::Type::Path(path) => {
            if let Some(qself) = &path.qself {
                bail!(unsupported(qself, "qualified type path"));
            }
            resolve_path_as_type(context, scope_path, &path.path)
        }
        syn::Type::Slice(slice) => {
            let item = syn_type_to_type(context, scope_path, &slice.elem)?;
            Ok(Type::Slice {
                item: Box::new(item),
            })
        }
        syn::Type::Tuple(tuple) if tuple.elems.is_empty() => Ok(Type::Unit),
        syn::Type::Reference(reference) => {
            let target = syn_type_to_type(context, scope_path, &reference.elem)?;
            if reference.mutability.is_some() {
                Ok(Type::RefMut {
                    target: Box::new(target),
                })
            } else {
                Ok(Type::Ref {
                    target: Box::new(target),
                })
            }
        }
        _ => Err(unsupported(type_, "type").into()),
    }
}

pub fn syn_return_type_to_type(
    context: &InterpreterContext,
    scope_path: &ScopePath,
    output: &syn::ReturnType,
) -> anyhow::Result<Type> {
    match output {
        syn::ReturnType::Default => Ok(Type::Unit),
        syn::ReturnType::Type(_, ty) => syn_type_to_type(context, scope_path, ty),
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

pub fn infer_generic_params(
    item: FunctionOrMethod<'_>,
    arguments: &[(Cow<'_, Span>, ValueBox)],
    call_span: &Span,
    call_func_span: &Span,
    type_hint: &TypeHint,
) -> anyhow::Result<IndexMap<GenericTypeParameter, Type>> {
    // println!("infer_generic_params");
    // dbg!(&arguments);
    // dbg!(&type_hint);
    // dbg!(&item);
    let mut inferred = IndexMap::<GenericTypeParameter, Type>::new();
    for ((provided_span, provided), expected) in arguments.iter().zip(item.argument_types()) {
        infer_generic_params_from_item(expected, provided_span, provided.type_(), &mut inferred)?;
    }
    match type_hint {
        TypeHint::Exact(type_) | TypeHint::Likely(type_) => {
            infer_generic_params_from_item(type_, call_span, item.return_type(), &mut inferred)?;
        }
        TypeHint::Infer => {}
    }
    for param in item.generics() {
        if !inferred.contains_key(param) {
            bail!(Error::new(
                ErrorId::CannotInferType,
                call_func_span,
                "type annotation needed",
                format!(
                    "cannot infer type of the type parameter `{}` declared on the {}",
                    param.ident(),
                    item.description_for_error(),
                ),
            ));
        };
    }

    for param in item.impl_generics() {
        if !inferred.contains_key(param) {
            bail!(Error::new(
                ErrorId::CannotInferType,
                call_func_span,
                "type annotation needed",
                format!(
                    "cannot infer type of the type parameter `{}` declared on the `impl` block containing {}",
                    param.ident(),
                    item.description_for_error(),
                ),
            ));
        };
    }

    Ok(inferred)
}

fn infer_generic_params_from_item(
    expected: &Type,
    provided_span: &Span,
    provided: &Type,
    out: &mut IndexMap<GenericTypeParameter, Type>,
) -> anyhow::Result<()> {
    if expected == provided {
        return Ok(());
    }

    match (expected, provided) {
        (Type::GenericParameter(expected_param), provided) => {
            infer_generic_params_from_param_and_other(
                provided_span,
                expected_param,
                provided,
                out,
            )?;
        }
        (expected, Type::GenericParameter(provided_param)) => {
            infer_generic_params_from_param_and_other(
                provided_span,
                provided_param,
                expected,
                out,
            )?;
        }
        (Type::Enum(expected), Type::Enum(provided)) => {
            if expected.enum_scope_path() == provided.enum_scope_path()
                && expected.generics().len() == provided.generics().len()
            {
                for (expected, provided) in expected.generics().iter().zip(provided.generics()) {
                    infer_generic_params_from_item(expected, provided_span, provided, out)?;
                }
            }
        }
        (Type::Struct(expected), Type::Struct(provided)) => {
            if expected.struct_scope_path() == provided.struct_scope_path()
                && expected.generics().len() == provided.generics().len()
            {
                for (expected, provided) in expected.generics().iter().zip(provided.generics()) {
                    infer_generic_params_from_item(expected, provided_span, provided, out)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn infer_generic_params_from_param_and_other(
    provided_span: &Span,
    param: &GenericTypeParameter,
    other: &Type,
    out: &mut IndexMap<GenericTypeParameter, Type>,
) -> anyhow::Result<()> {
    match out.entry(param.clone()) {
        indexmap::map::Entry::Vacant(entry) => {
            entry.insert(other.clone());
        }
        indexmap::map::Entry::Occupied(entry) => {
            if entry.get() != other {
                bail!(Error::new(
                    ErrorId::TypeMismatch,
                    provided_span,
                    format!(
                        "type mismatch: expected {}, provided {}",
                        entry.get(),
                        other
                    ),
                    "type mismatch",
                ));
            }
        }
    }

    Ok(())
}
