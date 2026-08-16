use {
    crate::{
        analysis::LocalBindingIdent,
        bail,
        binding::{BindingFrameKind, BindingFrames},
        context::InterpreterContext,
        definitions::{
            ConstDefinition, EnumItem, EnumVariantDefinition, EnumVariantItem,
            EnumVariantValueItem, FunctionDefinition, ImplItemDefinition, StructDefinition,
            StructItem, TraitInstance, TraitItem, TypeParameter,
        },
        ensure,
        error::{Context, Error, ErrorDetail, ErrorId, ErrorLevel, Result, unsupported},
        executor::{ExecutionContext, syn_type_to_type, syn_type_to_type_with_binding_frames},
        namespace::{
            MacroNamespaceItem, NamespaceKind, TypeNamespaceItemKind, ValueNamespaceItemKind,
        },
        scope::ScopeKind,
        scope_path::{EnumVariantPath, ScopePath, ScopePathComponent},
        scopes::AssociatedItemQuery,
        type_::{EnumType, StructType, Type, TypeHint, UnresolvedAssociatedType},
        value::ValueBox,
    },
    derive_more::From,
    itertools::{EitherOrBoth, Itertools},
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::collections::HashSet,
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathContext {
    Declaration,
    // Gains context to binding frames
    Expression,
    Import,
    VisibilitySpecifier,
}

pub fn resolve_path_as_enum_variant(
    context: &InterpreterContext,
    binding_frames: &BindingFrames,
    from_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    path_context: PathContext,
    error_level: ErrorLevel,
) -> crate::Result<EnumVariantPath> {
    let resolved = resolve_path(
        context,
        Some(binding_frames),
        from_scope_path,
        qself,
        path,
        NamespaceKind::Type,
        path_context,
        error_level,
    )?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::EnumVariant(item) => Ok(item.path().clone()),
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedEnumVariant,
                "enum variant",
                &resolved.description_for_error(),
                path,
                error_level,
            )),
        },
        // TODO: use generic args
        ResolvedPath::EnumVariant(resolved) => Ok(resolved.item.path().clone()),
        ResolvedPath::ValueNamespaceItem(_)
        | ResolvedPath::MacroNamespaceItem(_)
        | ResolvedPath::Type(_)
        | ResolvedPath::Trait(_)
        | ResolvedPath::EnumVariantValue(_)
        | ResolvedPath::Function(_)
        | ResolvedPath::ImplItem(_)
        | ResolvedPath::SelfValue(_) => {
            bail!(
                error_level,
                format!("requested resolve path as enum variant, got {resolved:?}")
            );
        }
    }
}

fn self_type(context: &InterpreterContext, from_scope_path: &ScopePath) -> Result<Option<Type>> {
    let mut walker = context.scopes.walker(from_scope_path.clone());
    loop {
        let scope = walker.current()?;
        if let Some(self_type) = &scope.self_type {
            return Ok(Some(self_type.clone()));
        }
        match scope.kind {
            ScopeKind::PackageRoot
            | ScopeKind::Module
            | ScopeKind::Impl
            | ScopeKind::Trait
            | ScopeKind::Type => {
                return Ok(None);
            }
            ScopeKind::Function
            | ScopeKind::Closure
            | ScopeKind::Block
            | ScopeKind::MatchArm
            | ScopeKind::ForLoop
            | ScopeKind::IfThen
            | ScopeKind::WhileLoop => {}
        }
        if !walker.go_to_parent() {
            return Ok(None);
        }
    }
}

pub fn resolve_path_as_type(
    context: &InterpreterContext,
    original_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    binding_frames: Option<&BindingFrames>,
    path_context: PathContext,
    error_level: ErrorLevel,
) -> Result<Type> {
    let mut args = ResolvePathInnerArgs {
        context,
        original_scope_path,
        qself,
        path,
        binding_frames,
        path_context,
        namespace: NamespaceKind::Type,
        error_level: ErrorLevel::Minimal,
    };
    match resolve_path_as_type_inner2(args.reborrow()) {
        Ok(value) => Ok(value),
        Err(err) => {
            if error_level == ErrorLevel::Minimal {
                // Nobody will look at this error, so skip the whole diagnostics pass.
                return Err(err);
            }
            args.error_level = error_level;
            match resolve_path_as_type_inner2(args) {
                Ok(output) => bail!(
                    error_level,
                    format!(
                        "unexpected success on diagnostics run\n\
                        previously errored with: {err}\n\
                        new output: {output:?}"
                    )
                ),
                Err(err) => Err(err),
            }
        }
    }
}

fn resolve_path_as_type_inner2(mut args: ResolvePathInnerArgs<'_>) -> Result<Type> {
    let result = resolve_path_as_type_inner(args.reborrow(), ResolveStage::Normal);

    if result.is_err() && use_lang_prelude_fallback(args.path, NamespaceKind::Type) {
        return resolve_path_as_type_inner(args, ResolveStage::LangPreludeFallback);
    }

    result
}

fn use_lang_prelude_fallback(path: &syn::Path, namespace: NamespaceKind) -> bool {
    path.leading_colon.is_none()
        && (namespace == NamespaceKind::Type || path.segments.len() > 1)
        && path
            .segments
            .first()
            .is_some_and(|segment| parse_builtin_type(&segment.ident.to_string()).is_some())
}

fn resolve_path_as_type_inner(
    mut args: ResolvePathInnerArgs<'_>,
    stage: ResolveStage,
) -> Result<Type> {
    let error_level = args.error_level;
    let resolved = resolve_path_inner(args.reborrow(), stage)?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::Enum(item) => Ok(Type::Enum(enum_to_type(
                args.context,
                &item,
                true,
                error_level,
            )?)),
            TypeNamespaceItemKind::Struct(item) => Ok(Type::Struct(struct_to_type(
                args.context,
                &item,
                true,
                error_level,
            )?)),
            TypeNamespaceItemKind::Union(_scope_path) => {
                Err(unsupported(args.path, "union", error_level))
            }
            TypeNamespaceItemKind::PrimitiveType(type_) => Ok(type_),
            TypeNamespaceItemKind::TypeAlias(_) => {
                Err(unsupported(args.path, "type alias", error_level))
            }
            TypeNamespaceItemKind::ExternCrate(_)
            | TypeNamespaceItemKind::Module(_)
            | TypeNamespaceItemKind::Trait(_)
            | TypeNamespaceItemKind::TraitAlias(_)
            | TypeNamespaceItemKind::EnumVariant(_) => Err(expected_x_got_y_error(
                ErrorId::ExpectedType,
                "type",
                &resolved.description_for_error(),
                args.path,
                error_level,
            )),
        },
        ResolvedPath::ImplItem(item) => match item {
            item @ (ImplItemDefinition::Method(_) | ImplItemDefinition::Const(_)) => {
                bail!(
                    error_level,
                    format!("requested resolve path as type, got {item:?}")
                )
            }
            ImplItemDefinition::Type(item) => {
                if let Some(type_) = item.type_() {
                    Ok(type_.clone())
                } else {
                    Ok(Type::AssociatedType(Box::new(
                        UnresolvedAssociatedType::new(
                            item.self_type().clone(),
                            item.trait_().clone(),
                            item.ident().clone(),
                        ),
                    )))
                }
            }
        },
        ResolvedPath::Type(type_) => Ok(type_),
        ResolvedPath::ValueNamespaceItem(_)
        | ResolvedPath::MacroNamespaceItem(_)
        | ResolvedPath::Trait(_)
        | ResolvedPath::EnumVariant(_)
        | ResolvedPath::EnumVariantValue(_)
        | ResolvedPath::Function(_)
        | ResolvedPath::SelfValue(_) => {
            bail!(
                error_level,
                format!("requested resolve path as type, got {resolved:?}")
            );
        }
    }
}

pub fn resolve_path_as_module(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
    path_context: PathContext,
    error_level: ErrorLevel,
) -> Result<ScopePath> {
    let resolved = resolve_path(
        context,
        None,
        from_scope_path,
        None,
        path,
        NamespaceKind::Type,
        path_context,
        error_level,
    )?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::Module(path) => Ok(path),
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedModule,
                "module",
                &resolved.description_for_error(),
                path,
                error_level,
            )),
        },
        ResolvedPath::ValueNamespaceItem(_)
        | ResolvedPath::MacroNamespaceItem(_)
        | ResolvedPath::Trait(_)
        | ResolvedPath::Type(_)
        | ResolvedPath::EnumVariant(_)
        | ResolvedPath::EnumVariantValue(_)
        | ResolvedPath::Function(_)
        | ResolvedPath::ImplItem(_)
        | ResolvedPath::SelfValue(_) => {
            bail!(
                error_level,
                format!("requested resolve path as module, got {resolved:?}")
            );
        }
    }
}

pub enum StructVariantOrUnion {
    Struct(StructType),
    EnumVariant(ResolvedEnumVariantItem),
    // Unions are not supported yet.
}

pub fn resolve_path_as_struct_variant_or_union(
    context: &InterpreterContext,
    binding_frames: &BindingFrames,
    from_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    path_context: PathContext,
    error_level: ErrorLevel,
) -> Result<StructVariantOrUnion> {
    let resolved = resolve_path(
        context,
        Some(binding_frames),
        from_scope_path,
        qself,
        path,
        NamespaceKind::Type,
        path_context,
        error_level,
    )?;
    match &resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::Struct(item) => Ok(StructVariantOrUnion::Struct(
                struct_to_type(context, item, true, error_level)?,
            )),
            TypeNamespaceItemKind::EnumVariant(item) => {
                let enum_item = context.scopes.enum_item(&item.path().enum_scope)?;
                Ok(StructVariantOrUnion::EnumVariant(ResolvedEnumVariantItem {
                    item: item.clone(),
                    type_: enum_to_type(context, enum_item, true, error_level)?,
                }))
            }
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedStructVariantOrUnion,
                "struct, variant or union",
                &resolved.description_for_error(),
                path,
                error_level,
            )),
        },
        ResolvedPath::Type(type_) => match type_ {
            Type::Struct(struct_type) => Ok(StructVariantOrUnion::Struct(struct_type.clone())),
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedStructVariantOrUnion,
                "struct, variant or union",
                &resolved.description_for_error(),
                path,
                error_level,
            )),
        },
        ResolvedPath::EnumVariant(variant) => {
            Ok(StructVariantOrUnion::EnumVariant(variant.clone()))
        }
        ResolvedPath::ValueNamespaceItem(_)
        | ResolvedPath::MacroNamespaceItem(_)
        | ResolvedPath::Trait(_)
        | ResolvedPath::EnumVariantValue(_)
        | ResolvedPath::Function(_)
        | ResolvedPath::ImplItem(_)
        | ResolvedPath::SelfValue(_) => {
            bail!(
                error_level,
                format!("requested resolve path a struct, variant or union, got {resolved:?}")
            );
        }
    }
}

pub fn resolve_path_as_trait(
    context: &InterpreterContext,
    binding_frames: Option<&BindingFrames>,
    from_scope_path: &ScopePath,
    path: &syn::Path,
    self_type: &Type,
    path_context: PathContext,
    error_level: ErrorLevel,
) -> Result<TraitInstance> {
    let resolved = resolve_path(
        context,
        binding_frames,
        from_scope_path,
        None,
        path,
        NamespaceKind::Type,
        path_context,
        error_level,
    )?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            TypeNamespaceItemKind::Trait(item) => {
                trait_to_instance(context, item, self_type, true, error_level)
            }
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedTrait,
                "trait",
                &resolved.description_for_error(),
                path,
                error_level,
            )),
        },
        ResolvedPath::Trait(instance) => Ok(instance),
        ResolvedPath::ValueNamespaceItem(_)
        | ResolvedPath::MacroNamespaceItem(_)
        | ResolvedPath::Type(_)
        | ResolvedPath::EnumVariant(_)
        | ResolvedPath::EnumVariantValue(_)
        | ResolvedPath::Function(_)
        | ResolvedPath::ImplItem(_)
        | ResolvedPath::SelfValue(_) => {
            bail!(
                error_level,
                format!("requested resolve path as trait, got {resolved:?}")
            );
        }
    }
}

pub fn resolve_path_as_value(
    mut context: ExecutionContext<'_, '_>,
    from_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    type_hint: &TypeHint,
) -> Result<ValueBox> {
    let error_level = context.error_level;
    // First, check if it matches a local variable.
    if qself.is_none() && path.segments.len() == 1 && path.segments[0].arguments.is_none() {
        let segment = &path.segments[0];
        let ident = &segment.ident;

        // Start searching from the most recent frame.
        let mut frames = context.binding_frames.iter().rev();
        let binding = loop {
            let Some(frame) = frames.next() else {
                break None;
            };
            // Start searching from the most recent binding
            // (it matters for shadowed bindings).
            if let Some(binding) = frame.bindings().iter().rev().find(|b| b.ident() == ident) {
                break Some(binding);
            }
            if !frame.kind().is_transparent() {
                break None;
            }
        };
        if let Some(binding) = binding {
            // TODO: handle place expressions and move semantics
            return Ok(binding.value().clone_handle());
        }
    }

    let resolved = resolve_path(
        context.interpreter,
        Some(context.binding_frames),
        from_scope_path,
        qself,
        path,
        NamespaceKind::Value,
        PathContext::Expression,
        context.error_level,
    )?;
    match resolved {
        ResolvedPath::ValueNamespaceItem(item) => match item {
            ValueNamespaceItemKind::Function(item) => Ok(item
                .definition(context.interpreter, context.error_level)?
                .as_value()),
            ValueNamespaceItemKind::Struct(item) => {
                let value = item
                    .definition(context.interpreter, context.error_level)?
                    .as_value(context.interpreter, &path.span(), type_hint, error_level)?
                    .context(
                        context.error_level,
                        "invalid value namespace item for struct",
                    )?;
                Ok(value)
            }
            ValueNamespaceItemKind::Variant(item) => item
                .definition(context.interpreter, context.error_level)?
                .as_value(context.interpreter, &path.span(), type_hint, error_level)?
                .context(
                    context.error_level,
                    "invalid value namespace item for variant",
                ),
            ValueNamespaceItemKind::Const(item) => item
                .definition(context.interpreter, context.error_level)?
                .evaluate(context.reborrow(), &path.span(), error_level),
            ValueNamespaceItemKind::Static(_) => {
                Err(unsupported(path, "static item", context.error_level))
            }
        },
        ResolvedPath::ImplItem(item) => match item {
            ImplItemDefinition::Method(definition) => Ok(definition.as_value()),
            ImplItemDefinition::Const(definition) => {
                definition.evaluate(context.reborrow(), &path.span(), error_level)
            }
            ImplItemDefinition::Type(..) => {
                bail!(context.error_level, "expected value, got associated type")
            }
        },
        ResolvedPath::SelfValue(definition) => definition
            .as_value(context.interpreter, &path.span(), type_hint, error_level)?
            .ok_or_else(|| {
                expected_x_got_y_error(
                    ErrorId::ExpectedValue,
                    "value",
                    &type_hint
                        .as_type()
                        .map(|t| t.description_for_error())
                        .unwrap_or_else(|| "a value".into()),
                    path,
                    context.error_level,
                )
            }),
        ResolvedPath::Function(value) => Ok(value.as_value()),
        ResolvedPath::Type(type_) => match type_ {
            Type::Struct(type_) => type_
                .struct_definition(context.interpreter, &path.span(), error_level)?
                .as_value(context.interpreter, &path.span(), type_hint, error_level)?
                .context(
                    context.error_level,
                    "requested resolve path as value, got non-value struct",
                ),
            _ => bail!(
                context.error_level,
                format!("requested resolve path as value, got {type_:?}")
            ),
        },
        ResolvedPath::TypeNamespaceItem(_)
        | ResolvedPath::MacroNamespaceItem(_)
        | ResolvedPath::Trait(_)
        | ResolvedPath::EnumVariant(_) => {
            bail!(
                context.error_level,
                format!("requested resolve path as value, got {resolved:?}")
            );
        }
        ResolvedPath::EnumVariantValue(variant) => variant
            .item
            .definition(context.interpreter, context.error_level)?
            .as_value(
                context.interpreter,
                &path.span(),
                &TypeHint::Exact(Type::Enum(variant.type_.clone())),
                error_level,
            )?
            .context(
                context.error_level,
                "failed to create value from ResolvedEnumVariantValueItem",
            ),
    }
}

#[derive(From)]
pub enum ValueDefinition {
    Local(LocalBindingIdent),
    Function(FunctionDefinition),
    Struct(StructDefinition),
    Variant(EnumVariantDefinition),
    Const(ConstDefinition),
}

pub fn resolve_path_as_value_definition(
    context: &InterpreterContext,
    binding_frames: &BindingFrames,
    from_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    allow_locals: bool,
    error_level: ErrorLevel,
) -> Result<ValueDefinition> {
    // First, check if it matches a local variable.
    if qself.is_none()
        && path.segments.len() == 1
        && path.segments[0].arguments.is_none()
        && allow_locals
    {
        let segment = &path.segments[0];
        let ident = &segment.ident;

        // Start searching from the most recent frame.
        let mut frames = binding_frames.iter().rev();
        let binding = loop {
            let Some(frame) = frames.next() else {
                break None;
            };
            // Start searching from the most recent binding
            // (it matters for shadowed bindings).
            if let Some(binding) = frame.bindings().iter().rev().find(|b| b.ident() == ident) {
                break Some(binding);
            }
            if !frame.kind().is_transparent() {
                break None;
            }
        };
        if let Some(binding) = binding {
            return Ok(binding.ident().clone().into());
        }
    }

    let resolved = resolve_path(
        context,
        Some(binding_frames),
        from_scope_path,
        qself,
        path,
        NamespaceKind::Value,
        PathContext::Expression,
        error_level,
    )?;
    match resolved {
        ResolvedPath::ValueNamespaceItem(item) => match item {
            ValueNamespaceItemKind::Function(item) => {
                Ok(item.definition(context, error_level)?.into())
            }
            ValueNamespaceItemKind::Struct(item) => {
                Ok(item.definition(context, error_level)?.into())
            }
            ValueNamespaceItemKind::Variant(item) => {
                Ok(item.definition(context, error_level)?.into())
            }
            ValueNamespaceItemKind::Const(item) => {
                Ok(item.definition(context, error_level)?.into())
            }
            ValueNamespaceItemKind::Static(_) => Err(unsupported(path, "static item", error_level)),
        },
        ResolvedPath::ImplItem(item) => match item {
            ImplItemDefinition::Method(definition) => Ok(definition.as_function().clone().into()),
            ImplItemDefinition::Const(definition) => Ok(definition.into()),
            ImplItemDefinition::Type(..) => {
                bail!(error_level, "expected value, got associated type")
            }
        },
        ResolvedPath::SelfValue(definition) => Ok(definition.into()),
        ResolvedPath::Function(value) => Ok(value.into()),
        ResolvedPath::Type(type_) => match type_ {
            Type::Struct(type_) => Ok(type_
                .struct_definition(context, &path.span(), error_level)?
                .into()),
            _ => bail!(
                error_level,
                format!("requested resolve path as value, got {type_:?}")
            ),
        },
        ResolvedPath::TypeNamespaceItem(_)
        | ResolvedPath::MacroNamespaceItem(_)
        | ResolvedPath::Trait(_)
        | ResolvedPath::EnumVariant(_) => {
            bail!(
                error_level,
                format!("requested resolve path as value, got {resolved:?}")
            );
        }
        ResolvedPath::EnumVariantValue(variant) => {
            // The resolved path carries the enum's generic arguments (e.g. the
            // turbofish in `E::<u32>::U`). Without applying them the definition would
            // still hold the enum's own parameters as placeholders.
            let definition = variant.item.definition(context, error_level)?;
            let mapping = definition
                .enum_()
                .type_params()
                .create_mapping(variant.type_.generics())?;
            Ok(definition
                .substitute_params(context, &path.span(), &mapping, error_level)?
                .into())
        }
    }
}

fn expected_x_got_y_error(
    error_id: ErrorId,
    expected: &str,
    found: &str,
    path: &syn::Path,
    error_level: ErrorLevel,
) -> Error {
    Error::new(
        error_id,
        path,
        format!("expected {expected}, found {found}"),
        format!("not a {expected}"),
        error_level,
    )
}

// #[derive(Debug, Clone, Serialize, Deserialize, From, Deref, DerefMut)]
// pub struct NeverEqual<T>(T);

// impl<T> PartialEq for NeverEqual<T> {
//     fn eq(&self, _other: &Self) -> bool {
//         false
//     }
// }

#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
#[allow(
    clippy::enum_variant_names,
    reason = "just Type as variant name would be confusing because it's not just types"
)]
pub enum ResolvedPath {
    TypeNamespaceItem(TypeNamespaceItemKind),
    Type(Type),
    Trait(TraitInstance),
    // TODO: generic enum variant paths
    EnumVariant(ResolvedEnumVariantItem),
    ValueNamespaceItem(ValueNamespaceItemKind),
    ImplItem(ImplItemDefinition),
    SelfValue(StructDefinition),
    Function(FunctionDefinition),
    // TODO: use EnumVariantDefinition instead
    EnumVariantValue(ResolvedEnumVariantValueItem),
    MacroNamespaceItem(MacroNamespaceItem),
}

/// Same as `ResolvedPath`, but excluding `SelfValue` variant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
#[allow(
    clippy::enum_variant_names,
    reason = "just Type as variant name would be confusing because it's not just types"
)]
pub enum ResolvedImportPath {
    TypeNamespaceItem(TypeNamespaceItemKind),
    ValueNamespaceItem(ValueNamespaceItemKind),
    MacroNamespaceItem(MacroNamespaceItem),
}

fn trait_to_instance(
    context: &InterpreterContext,
    trait_: TraitItem,
    self_type: &Type,
    evaluate_default: bool,
    error_level: ErrorLevel,
) -> Result<TraitInstance> {
    let mut arguments = Vec::new();
    let self_param = trait_
        .all_generics()
        .first()
        .context(error_level, "missing Self generic param for trait")?;

    let mut binding_frames = BindingFrames::new();
    let binding_frame = binding_frames.push_frame(
        BindingFrameKind::TraitDefault,
        trait_.trait_path().clone().into(),
    );
    binding_frame.add_generic(self_param.clone(), self_type.clone());

    for param in trait_.explicit_generics() {
        let arg = if evaluate_default && let Some(default) = param.default() {
            syn_type_to_type_with_binding_frames(
                context,
                &trait_.trait_path().clone().into(),
                default,
                Some(&binding_frames),
                PathContext::Declaration,
                error_level,
            )?
        } else {
            Type::GenericParameter(param.clone())
        };
        arguments.push(arg.clone());
        binding_frames.last_mut()?.add_generic(param.clone(), arg);
    }
    binding_frames.pop_frame()?;

    Ok(TraitInstance { arguments, trait_ })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedEnumVariantItem {
    pub item: EnumVariantItem,
    pub type_: EnumType,
}

impl ResolvedEnumVariantItem {
    pub fn description_for_error(&self) -> String {
        format!(
            "enum variant `{}{}::{}`",
            self.type_.enum_scope_path(),
            if self.type_.generics().is_empty() {
                String::new()
            } else {
                self.type_.generics().iter().join(", ")
            },
            self.item.ident()
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedEnumVariantValueItem {
    pub item: EnumVariantValueItem,
    pub type_: EnumType,
}

impl ResolvedEnumVariantValueItem {
    pub fn description_for_error(&self) -> String {
        format!(
            "enum variant `{}{}::{}`",
            self.type_.enum_scope_path(),
            if self.type_.generics().is_empty() {
                String::new()
            } else {
                self.type_.generics().iter().join(", ")
            },
            self.item.path().variant
        )
    }
}

impl ResolvedPath {
    pub fn description_for_error(&self) -> String {
        match self {
            ResolvedPath::TypeNamespaceItem(item) => item.description_for_error(),
            ResolvedPath::ValueNamespaceItem(item) => item.description_for_error(),
            ResolvedPath::MacroNamespaceItem(item) => item.description_for_error(),
            ResolvedPath::Type(type_) => type_.description_for_error(),
            ResolvedPath::Trait(trait_) => trait_.description_for_error(),
            ResolvedPath::EnumVariant(variant) => variant.description_for_error(),
            ResolvedPath::EnumVariantValue(variant) => variant.description_for_error(),
            ResolvedPath::ImplItem(item) => item.description_for_error(),
            ResolvedPath::SelfValue(_) => "value".into(),
            ResolvedPath::Function(item) => format!("function `{}`", item.ident()),
        }
    }
}

fn ensure_no_leading_colon(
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

fn generics_not_allowed_err(
    segment: &syn::PathSegment,
    what: &str,
    error_level: ErrorLevel,
) -> Error {
    let args_text = match &segment.arguments {
        syn::PathArguments::None => {
            return Error::new_spanless(
                ErrorId::Internal,
                "unexpected empty path arguments",
                error_level,
            );
        }
        syn::PathArguments::AngleBracketed(args) => {
            let Some(arg) = args.args.first() else {
                return Error::new_spanless(
                    ErrorId::Internal,
                    "unexpected empty path arguments",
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

fn ensure_keyword_is_first_segment(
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

fn unresolved_name_error(pos: &ResolutionPos, ctx: SegmentContext<'_>) -> Error {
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

/// Per-segment context.
#[derive(Clone, Copy)]
struct SegmentContext<'a> {
    interpreter: &'a InterpreterContext,
    path_context: PathContext,
    /// The whole path being resolved (used for error reporting).
    path: &'a syn::Path,
    /// What kind of item the caller is looking up.
    final_namespace: NamespaceKind,
    /// What kind of item is expected for the current segment.
    segment_namespace: NamespaceKind,
    /// The current segment.
    segment: &'a syn::PathSegment,
    is_first_segment: bool,
    is_last_segment: bool,
    /// Scope that contains the original path (for visibility resolution).
    original_scope_path: &'a ScopePath,

    stage: ResolveStage,

    qself_type: Option<&'a Type>,
    qself: Option<&'a syn::QSelf>,

    binding_frames: Option<&'a BindingFrames>,

    error_level: ErrorLevel,
}

impl<'a> SegmentContext<'a> {
    fn qself_span(&self) -> Span {
        if let Some(qself) = self.qself {
            let end_span = qself
                .position
                .checked_sub(1)
                .and_then(|i| self.path.segments.get(i))
                .map(|end| end.span())
                .unwrap_or_else(|| self.path.span());
            qself
                .span()
                .join(&end_span)
                .unwrap_or_else(|| qself.span().into_owned())
        } else {
            self.path.span().into_owned()
        }
    }
}

fn parse_builtin_type(name: &str) -> Option<Type> {
    Some(match name {
        "bool" => Type::BOOL,
        "char" => Type::CHAR,
        "i8" => Type::I8,
        "i16" => Type::I16,
        "i32" => Type::I32,
        "i64" => Type::I64,
        "i128" => Type::I128,
        "isize" => Type::ISIZE,
        "u8" => Type::U8,
        "u16" => Type::U16,
        "u32" => Type::U32,
        "u64" => Type::U64,
        "u128" => Type::U128,
        "usize" => Type::USIZE,
        "f32" => Type::F32,
        "f64" => Type::F64,
        "f128" => Type::F128,
        "f16" => Type::F16,
        "str" => Type::Str,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy)]
enum LookupType {
    Regular,
    GlobImports,
    Preludes,
}

fn enum_to_type(
    ctx: &InterpreterContext,
    item: &EnumItem,
    evaluate_default: bool,
    error_level: ErrorLevel,
) -> Result<EnumType> {
    let mut arguments = Vec::new();
    for param in item.type_params() {
        let arg = if evaluate_default && let Some(default) = param.default() {
            syn_type_to_type(
                ctx,
                item.enum_scope_path(),
                default,
                PathContext::Declaration,
                error_level,
            )?
        } else {
            Type::GenericParameter(param.clone())
        };
        arguments.push(arg);
    }
    Ok(EnumType::new(item.enum_scope_path().clone(), arguments))
}

fn struct_to_type(
    ctx: &InterpreterContext,
    item: &StructItem,
    evaluate_default: bool,
    error_level: ErrorLevel,
) -> Result<StructType> {
    let mut arguments = Vec::new();
    for param in item.generics() {
        let arg = if evaluate_default && let Some(default) = param.default() {
            syn_type_to_type(
                ctx,
                item.struct_scope_path(),
                default,
                PathContext::Declaration,
                error_level,
            )?
        } else {
            Type::GenericParameter(param.clone())
        };
        arguments.push(arg);
    }
    Ok(StructType::new(item.struct_scope_path().clone(), arguments))
}

fn scope_to_type(
    ctx: &InterpreterContext,
    scope_path: &ScopePath,
    error_level: ErrorLevel,
) -> Result<Option<Type>> {
    let Some((parent_path, ScopePathComponent::Type(ident))) = scope_path.split_last() else {
        return Ok(None);
    };
    let item = ctx
        .scopes
        .get(&parent_path)?
        .type_namespace
        .get(&ident)
        .context(error_level, "missing item")?;
    match &item.kind {
        TypeNamespaceItemKind::Enum(item) => Ok(Some(Type::Enum(enum_to_type(
            ctx,
            item,
            true,
            error_level,
        )?))),
        TypeNamespaceItemKind::Struct(item) => Ok(Some(Type::Struct(struct_to_type(
            ctx,
            item,
            true,
            error_level,
        )?))),
        TypeNamespaceItemKind::PrimitiveType(type_) => Ok(Some(type_.clone())),
        _ => Ok(None),
    }
}

fn scope_to_trait(ctx: &SegmentContext, scope_path: &ScopePath) -> Result<Option<TraitInstance>> {
    let Some((parent_path, ScopePathComponent::Trait(ident))) = scope_path.split_last() else {
        return Ok(None);
    };
    let Some(self_type) = ctx.qself_type else {
        return Ok(None);
    };
    let item = ctx
        .interpreter
        .scopes
        .get(&parent_path)?
        .type_namespace
        .get(&ident)
        .context(ctx.error_level, "missing item")?
        .kind
        .as_trait()
        .context(ctx.error_level, "item is not trait")?;
    Ok(Some(trait_to_instance(
        ctx.interpreter,
        item.clone(),
        self_type,
        true,
        ctx.error_level,
    )?))
}

/// Try to resolve the current segment against the namespaces of `scope` (and
/// the builtin type prelude). Returns `Ok(Some(_))` on success, `Ok(None)` if
/// the name isn't here (caller may walk to a parent scope), or an error if
/// the name was found but didn't fit `ctx.lookup_query`.
fn lookup_segment_in_scope(
    ctx: SegmentContext<'_>,
    pos: &ResolutionPos,
    lookup_type: LookupType,
    visited_scopes: &mut HashSet<ScopePath>,
) -> Result<ResolvedPath> {
    let error_level = ctx.error_level;
    let mut error_details = Vec::new();

    match lookup_type {
        LookupType::Regular => {
            match ctx.segment_namespace {
                NamespaceKind::Type => {
                    let current_scope_path = match pos {
                        ResolutionPos::Scope(scope_path) => Some(scope_path),
                        // For enum variant resolution.
                        ResolutionPos::Type(Type::Enum(type_)) => Some(type_.enum_scope_path()),
                        _ => None,
                    };
                    if let Some(current_scope_path) = current_scope_path {
                        let scope = ctx.interpreter.scopes.get(current_scope_path)?;
                        if ctx.is_first_segment
                            && let Some(param) = scope.find_generic_param(&ctx.segment.ident)
                        {
                            return Ok(ResolvedPath::Type(Type::GenericParameter(param.clone())));
                        } else if let Some((item_ident, item)) =
                            scope.type_namespace.get_key_value(&ctx.segment.ident)
                        {
                            if item.visibility.is_visible_in(ctx.original_scope_path) {
                                if let (
                                    ResolutionPos::Type(Type::Enum(type_)),
                                    TypeNamespaceItemKind::EnumVariant(item),
                                ) = (pos, &item.kind)
                                {
                                    return Ok(ResolvedPath::EnumVariant(
                                        ResolvedEnumVariantItem {
                                            item: item.clone(),
                                            type_: type_.clone(),
                                        },
                                    ));
                                }
                                return Ok(ResolvedPath::TypeNamespaceItem(item.kind.clone()));
                            } else if error_level == ErrorLevel::Detailed {
                                error_details.push(ErrorDetail::new(
                                    ErrorId::UnresolvedName,
                                    item_ident,
                                    format!(
                                        "{} is unavailable due to visibility specifier",
                                        item.kind.description_for_error()
                                    ),
                                    None,
                                    error_level,
                                ));
                            }
                        }
                    }
                }
                NamespaceKind::Value => {
                    let current_scope_path = match pos {
                        ResolutionPos::Scope(scope_path) => Some(scope_path),
                        // For enum variant resolution.
                        ResolutionPos::Type(Type::Enum(type_)) => Some(type_.enum_scope_path()),
                        _ => None,
                    };
                    if let Some(current_scope_path) = current_scope_path {
                        let scope = ctx.interpreter.scopes.get(current_scope_path)?;
                        if let Some((item_ident, item)) =
                            scope.value_namespace.get_key_value(&ctx.segment.ident)
                        {
                            if item.visibility.is_visible_in(ctx.original_scope_path) {
                                if let (
                                    ResolutionPos::Type(Type::Enum(type_)),
                                    ValueNamespaceItemKind::Variant(item),
                                ) = (pos, &item.kind)
                                {
                                    return Ok(ResolvedPath::EnumVariantValue(
                                        ResolvedEnumVariantValueItem {
                                            item: item.clone(),
                                            type_: type_.clone(),
                                        },
                                    ));
                                }
                                return Ok(ResolvedPath::ValueNamespaceItem(item.kind.clone()));
                            } else if error_level == ErrorLevel::Detailed {
                                error_details.push(ErrorDetail::new(
                                    ErrorId::UnresolvedName,
                                    item_ident,
                                    format!(
                                        "{} is unavailable due to visibility specifier",
                                        item.kind.description_for_error()
                                    ),
                                    None,
                                    error_level,
                                ));
                            }
                        }
                    }
                }
                NamespaceKind::Macro => {
                    if let ResolutionPos::Scope(pos) = pos {
                        let scope = ctx.interpreter.scopes.get(pos)?;
                        if let Some((item_ident, item)) =
                            scope.macro_namespace.get_key_value(&ctx.segment.ident)
                        {
                            if item.visibility.is_visible_in(ctx.original_scope_path) {
                                return Ok(ResolvedPath::MacroNamespaceItem(item.clone()));
                            } else if error_level == ErrorLevel::Detailed {
                                error_details.push(ErrorDetail::new(
                                    ErrorId::UnresolvedName,
                                    item_ident,
                                    format!(
                                        "{} is unavailable due to visibility specifier",
                                        item.description_for_error()
                                    ),
                                    None,
                                    error_level,
                                ));
                            }
                        }
                    }
                }
            }

            if !ctx.is_first_segment
                && (ctx.path_context == PathContext::Expression
                    || ctx.path_context == PathContext::Declaration)
            {
                let current_type = match pos {
                    ResolutionPos::Scope(scope_path) => {
                        scope_to_type(ctx.interpreter, scope_path, error_level)?
                    }
                    ResolutionPos::Type(type_) => Some(type_.clone()),
                    ResolutionPos::Trait(_) => None,
                };
                if let Some(type_) = current_type {
                    let query = AssociatedItemQuery {
                        ctx: ctx.interpreter,
                        self_type: &type_,
                        ident: &ctx.segment.ident,
                        only_methods_with_receiver: false,
                        only_in_scope: true,
                        from_scope_path: ctx.original_scope_path,
                        binding_frames: ctx.binding_frames,
                        error_level,
                        namespace: Some(ctx.segment_namespace),
                    };
                    match ctx.interpreter.scopes.associated_item(query) {
                        Ok(impl_item) => return Ok(ResolvedPath::ImplItem(impl_item)),
                        Err(err) => {
                            if error_level == ErrorLevel::Detailed {
                                error_details.extend_from_slice(
                                    err.details_filtering_first(ErrorId::AssociatedItemNotFound),
                                );
                            }
                        }
                    }
                    if let Some(bindings) = ctx.binding_frames
                        && ctx.segment_namespace == NamespaceKind::Type
                    {
                        for trait_ in bindings
                            .iter()
                            .rev()
                            .find(|frame| !frame.kind().is_transparent())
                            .context(error_level, "missing non-transparent frame")?
                            .bounds()
                            .trait_impls(&type_)
                        {
                            if let Some(item) = trait_
                                .trait_
                                .items()
                                .iter()
                                .find(|i| i.ident == ctx.segment.ident && i.kind.is_type())
                            {
                                let type_ = UnresolvedAssociatedType::new(
                                    type_,
                                    trait_.clone(),
                                    item.ident.clone(),
                                );
                                return Ok(ResolvedPath::Type(Type::AssociatedType(Box::new(
                                    type_,
                                ))));
                            }
                        }
                    }
                }
                let current_trait = match pos {
                    ResolutionPos::Scope(scope_path) => scope_to_trait(&ctx, scope_path)?,
                    ResolutionPos::Type(_) => None,
                    ResolutionPos::Trait(trait_) => Some(trait_.clone()),
                };
                if let Some(trait_instance) = current_trait
                    && trait_instance
                        .trait_
                        .items()
                        .iter()
                        .any(|item| item.ident == ctx.segment.ident)
                {
                    if let Some(qself_type) = ctx.qself_type {
                        tracing::trace!(
                            "segment lookup in trait {} for type {:?}",
                            trait_instance.trait_.ident(),
                            qself_type
                        );
                        let impl_ = ctx
                            .interpreter
                            .scopes
                            .trait_impl(
                                ctx.interpreter,
                                qself_type,
                                (&trait_instance).into(),
                                &ctx.segment.span(),
                                error_level,
                            )
                            .map_err(|err| {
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
                                .with_details(
                                    err.details_filtering_first(ErrorId::MissingTraitImpl),
                                )
                            })?;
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
                        bail!(unsupported(ctx.path, "path to trait item", error_level));
                    }
                }
            }

            bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
        }
        LookupType::GlobImports => {
            let ResolutionPos::Scope(scope_pos) = pos else {
                bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
            };
            let scope = ctx.interpreter.scopes.get(scope_pos)?;
            let mut candidates = Vec::new();
            for import in &scope.glob_imports {
                if visited_scopes.insert(import.base_scope.clone()) {
                    let base_scope = ctx.interpreter.scopes.get(&import.base_scope)?;
                    match lookup_segment_in_scope(
                        ctx,
                        &ResolutionPos::Scope(base_scope.path.clone()),
                        LookupType::Regular,
                        visited_scopes,
                    ) {
                        Ok(output) => {
                            candidates.push((import, output));
                            continue;
                        }
                        Err(err) => {
                            if error_level == ErrorLevel::Detailed {
                                error_details.extend_from_slice(
                                    err.details_filtering_first(ErrorId::UnresolvedNameInPath),
                                );
                            }
                        }
                    }
                    match lookup_segment_in_scope(
                        ctx,
                        &ResolutionPos::Scope(base_scope.path.clone()),
                        LookupType::GlobImports,
                        visited_scopes,
                    ) {
                        Ok(output) => {
                            candidates.push((import, output));
                        }
                        Err(err) => {
                            if error_level == ErrorLevel::Detailed {
                                error_details.extend_from_slice(
                                    err.details_filtering_first(ErrorId::UnresolvedNameInPath),
                                );
                            }
                        }
                    }
                }
            }
            if candidates.len() > 1 {
                if candidates.iter().map(|(_, resolved)| resolved).all_equal() {
                    return Ok(candidates.pop().unwrap().1);
                } else {
                    let mut error = Error::new(
                        ErrorId::AmbiguousGlobImport,
                        &ctx.path,
                        "ambiguous glob import",
                        "ambiguous because of multiple glob imports of a name in the same module",
                        error_level,
                    );
                    for (import, resolved) in candidates {
                        error = error.with_detail(
                            &import.span,
                            format!("import of {} here", resolved.description_for_error()),
                        );
                    }
                    Err(error.with_details(&error_details))
                }
            } else if let Some((_, resolved)) = candidates.pop() {
                Ok(resolved)
            } else {
                bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
            }
        }
        LookupType::Preludes => {
            let ResolutionPos::Scope(scope_pos) = pos else {
                bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
            };
            let scope = ctx.interpreter.scopes.get(scope_pos)?;
            if ctx.stage == ResolveStage::Normal {
                if ctx.segment_namespace == NamespaceKind::Type {
                    // Search in extern prelude.
                    let package_id = scope.path.package_id();
                    if let Some(dep_package_id) = ctx
                        .interpreter
                        .scopes
                        .extern_prelude(package_id)?
                        .get(&ctx.segment.ident)
                    {
                        return Ok(ResolvedPath::TypeNamespaceItem(
                            TypeNamespaceItemKind::Module(ScopePath::new_package_root(
                                dep_package_id.clone(),
                            )),
                        ));
                    }
                }

                // TODO: depends on edition and dependencies
                let core_prelude_path =
                    ScopePath::parse_std_module_path("core::prelude::rust_2024")?;

                if let Ok(prelude_scope) = ctx.interpreter.scopes.get(&core_prelude_path) {
                    if visited_scopes.insert(core_prelude_path.clone()) {
                        match lookup_segment_in_scope(
                            ctx,
                            &ResolutionPos::Scope(prelude_scope.path.clone()),
                            LookupType::Regular,
                            visited_scopes,
                        ) {
                            Ok(output) => {
                                return Ok(output);
                            }
                            Err(err) => {
                                if error_level == ErrorLevel::Detailed {
                                    error_details.extend_from_slice(
                                        err.details_filtering_first(ErrorId::UnresolvedNameInPath),
                                    );
                                }
                            }
                        }
                        match lookup_segment_in_scope(
                            ctx,
                            &ResolutionPos::Scope(prelude_scope.path.clone()),
                            LookupType::GlobImports,
                            visited_scopes,
                        ) {
                            Ok(output) => {
                                return Ok(output);
                            }
                            Err(err) => {
                                if error_level == ErrorLevel::Detailed {
                                    error_details.extend_from_slice(
                                        err.details_filtering_first(ErrorId::UnresolvedNameInPath),
                                    );
                                }
                            }
                        }
                    }
                }
            }

            if ctx.segment_namespace == NamespaceKind::Type {
                // Search in language prelude.
                if let Some(builtin_type) = parse_builtin_type(&ctx.segment.ident.to_string()) {
                    let resolved = ResolvedPath::Type(builtin_type);
                    return Ok(resolved);
                }
            }

            bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
        }
    }
}

/// Resolve a regular identifier path segment by searching `pos` and any
/// enclosing scopes (for the first segment) or just `pos` itself (otherwise).
fn resolve_regular_segment(
    context: &InterpreterContext,
    pos: &ResolutionPos,
    ctx: SegmentContext<'_>,
) -> Result<ResolvedPath> {
    let mut error_details = Vec::new();

    if ctx.is_first_segment && ctx.stage == ResolveStage::LangPreludeFallback {
        match resolve_regular_segment_stage(context, pos, ctx, LookupType::Preludes) {
            Ok(output) => return Ok(output),
            Err(err) => {
                if ctx.error_level == ErrorLevel::Detailed {
                    error_details.extend_from_slice(
                        err.details_filtering_first(ErrorId::UnresolvedNameInPath),
                    );
                }
            }
        }
        bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
    }

    match resolve_regular_segment_stage(context, pos, ctx, LookupType::Regular) {
        Ok(output) => return Ok(output),
        Err(err) => {
            if ctx.error_level == ErrorLevel::Detailed {
                error_details
                    .extend_from_slice(err.details_filtering_first(ErrorId::UnresolvedNameInPath));
            }
        }
    }

    match resolve_regular_segment_stage(context, pos, ctx, LookupType::GlobImports) {
        Ok(output) => return Ok(output),
        Err(err) => {
            if ctx.error_level == ErrorLevel::Detailed {
                error_details
                    .extend_from_slice(err.details_filtering_first(ErrorId::UnresolvedNameInPath));
            }
        }
    }

    if ctx.is_first_segment {
        match resolve_regular_segment_stage(context, pos, ctx, LookupType::Preludes) {
            Ok(output) => return Ok(output),
            Err(err) => {
                if ctx.error_level == ErrorLevel::Detailed {
                    error_details.extend_from_slice(
                        err.details_filtering_first(ErrorId::UnresolvedNameInPath),
                    );
                }
            }
        }
    }

    if error_details.first().is_some_and(|d| {
        d.id() == ErrorId::AmbiguousGlobImport || d.id() == ErrorId::MissingTraitImpl
    }) {
        Err(Error::from_details(error_details))
    } else {
        Err(unresolved_name_error(pos, ctx).with_details(&error_details))
    }
}

fn lookup_type_parameter_in_binding_frame<'a>(ctx: SegmentContext<'a>) -> Option<&'a Type> {
    let binding_frames_allowed = ctx.binding_frames.is_some()
        || ctx.final_namespace == NamespaceKind::Value
        || ctx.path_context == PathContext::Expression;
    if !ctx.is_first_segment
        || ctx.segment_namespace != NamespaceKind::Type
        || !binding_frames_allowed
    {
        return None;
    }
    let ident = &ctx.segment.ident;

    let binding_frames = ctx.binding_frames?;

    // Start searching from the most recent frame.
    let mut frames = binding_frames.iter().rev();
    loop {
        let frame = frames.next()?;
        // Start searching from the most recent binding
        // (it matters for shadowed bindings).
        if let Some((_, type_)) = frame.generics().iter().find(|(k, _)| k.ident() == ident) {
            return Some(type_);
        }
        if !frame.kind().is_transparent() {
            return None;
        }
    }
}

fn resolve_regular_segment_stage(
    context: &InterpreterContext,
    pos: &ResolutionPos,
    ctx: SegmentContext<'_>,
    lookup_type: LookupType,
) -> Result<ResolvedPath> {
    let mut error_details = Vec::new();

    if ctx.is_first_segment
        && ctx.stage == ResolveStage::Normal
        && let ResolutionPos::Scope(scope_path) = pos
    {
        if let Some(type_) = lookup_type_parameter_in_binding_frame(ctx) {
            return Ok(ResolvedPath::Type(type_.clone()));
        }
        let mut walker = context.scopes.walker(scope_path.clone());
        loop {
            let mut visited_scopes = HashSet::new();
            match lookup_segment_in_scope(
                ctx,
                &ResolutionPos::Scope(walker.current_path().clone()),
                lookup_type,
                &mut visited_scopes,
            ) {
                Ok(resolved) => return Ok(resolved),
                Err(err) => {
                    if ctx.error_level == ErrorLevel::Detailed {
                        error_details.extend_from_slice(
                            err.details_filtering_first(ErrorId::UnresolvedNameInPath),
                        );
                    }
                }
            }
            // Items brought in scope outside of the current module are not
            // visible inside the module — stop once we've walked up to one.
            if walker.current_path().is_module() || !walker.go_to_parent() {
                break;
            }
        }
    } else {
        let mut visited_scopes = HashSet::new();
        match lookup_segment_in_scope(ctx, pos, lookup_type, &mut visited_scopes) {
            Ok(resolved) => return Ok(resolved),
            Err(err) => {
                if ctx.error_level == ErrorLevel::Detailed {
                    error_details.extend_from_slice(
                        err.details_filtering_first(ErrorId::UnresolvedNameInPath),
                    );
                }
            }
        }
    }
    bail!(unresolved_name_error(pos, ctx).with_details(&error_details));
}

fn resolve_super_segment(
    pos: ResolutionPos,
    super_allowed: bool,
    ctx: SegmentContext<'_>,
) -> Result<ResolvedPath> {
    // `super` is only allowed at the start of a path or following `self` or
    // another `super`.
    if !super_allowed {
        bail!(Error::new(
            ErrorId::KeywordNotAtStartOfPath,
            &ctx.segment.ident,
            format!(
                "`{}` in paths can only be used in start position",
                ctx.segment.ident
            ),
            "invalid path",
            ctx.error_level,
        ));
    }
    let ResolutionPos::Scope(pos) = pos else {
        bail!(ctx.error_level, "unexpected super in non-scope position");
    };
    let current_module = if ctx.is_first_segment {
        // Initial scope can be (for example) inside an impl or a function,
        // but the first `super` refers to the parent of the current module.
        pos.current_module_or_root()
    } else {
        // Previous segments could only be `self` or `super`, so
        // `pos` cannot point at anything other than a module or root.
        ensure!(
            pos.is_module() || pos.is_package_root(),
            ctx.error_level,
            format!("unexpected pos while handling super: {pos:?}")
        );
        pos
    };
    let parent = current_module.parent().ok_or_else(|| {
        Error::new(
            ErrorId::TooManySuperInPath,
            &ctx.segment.ident,
            "too many leading `super` keywords",
            "too many `super`",
            ctx.error_level,
        )
    })?;
    // Previous module could be nested in another non-module scope, so we
    // need to descend to the module scope again.
    Ok(ResolvedPath::TypeNamespaceItem(
        TypeNamespaceItemKind::Module(parent.current_module_or_root()),
    ))
}

fn resolve_self_type_segment(ctx: SegmentContext<'_>) -> Result<ResolvedPath> {
    let self_type = if let Some(type_) = lookup_type_parameter_in_binding_frame(ctx) {
        type_.clone()
    } else {
        self_type(ctx.interpreter, ctx.original_scope_path)?.ok_or_else(|| {
            Error::new(
                ErrorId::UnresolvedName,
                &ctx.segment,
                "cannot find type `Self` in this scope",
                "`Self` is only available in impls, traits, and type definitions",
                ctx.error_level,
            )
        })?
    };

    match ctx.segment_namespace {
        NamespaceKind::Type => Ok(ResolvedPath::Type(self_type)),
        NamespaceKind::Value => match &self_type {
            Type::Struct(struct_) => {
                let definition = struct_.struct_definition(
                    ctx.interpreter,
                    &ctx.path.span(),
                    ctx.error_level,
                )?;
                Ok(ResolvedPath::SelfValue(definition))
            }
            _ => {
                bail!(expected_x_got_y_error(
                    ErrorId::ExpectedValue,
                    "value",
                    &self_type.description_for_error(),
                    ctx.path,
                    ctx.error_level
                ));
            }
        },
        NamespaceKind::Macro => bail!(unsupported(&ctx.segment, "macro", ctx.error_level)),
    }
}

// TODO: take `ResolvePathInnerArgs` (or a public equivalent) instead of 8 positional args.
#[allow(clippy::too_many_arguments)]
pub fn resolve_path(
    context: &InterpreterContext,
    binding_frames: Option<&BindingFrames>,
    original_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    namespace: NamespaceKind,
    path_context: PathContext,
    error_level: ErrorLevel,
) -> Result<ResolvedPath> {
    match resolve_path_inner2(ResolvePathInnerArgs {
        context,
        original_scope_path,
        qself,
        path,
        namespace,
        path_context,
        binding_frames,
        error_level: ErrorLevel::Minimal,
    }) {
        Ok(value) => Ok(value),
        Err(err) => {
            if error_level == ErrorLevel::Minimal {
                // Nobody will look at this error, so skip the whole diagnostics pass.
                return Err(err);
            }
            match resolve_path_inner2(ResolvePathInnerArgs {
                context,
                original_scope_path,
                qself,
                path,
                namespace,
                path_context,
                binding_frames,
                error_level,
            }) {
                Ok(output) => bail!(
                    error_level,
                    format!(
                        "unexpected success on diagnostics run\n\
                        previously errored with: {err}\n\
                        new output: {output:?}"
                    )
                ),
                Err(err) => Err(err),
            }
        }
    }
}

fn resolve_path_inner2(mut args: ResolvePathInnerArgs<'_>) -> Result<ResolvedPath> {
    let result = resolve_path_inner(args.reborrow(), ResolveStage::Normal);

    if result.is_err()
        && args.qself.is_none()
        && use_lang_prelude_fallback(args.path, args.namespace)
    {
        return resolve_path_inner(args, ResolveStage::LangPreludeFallback);
    }

    result
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ResolveStage {
    Normal,
    LangPreludeFallback,
}

#[derive(Debug)]
struct ResolvePathInnerArgs<'a> {
    context: &'a InterpreterContext,
    original_scope_path: &'a ScopePath,
    qself: Option<&'a syn::QSelf>,
    path: &'a syn::Path,
    namespace: NamespaceKind,
    path_context: PathContext,
    binding_frames: Option<&'a BindingFrames>,
    error_level: ErrorLevel,
}

impl<'a> ResolvePathInnerArgs<'a> {
    fn reborrow(&mut self) -> ResolvePathInnerArgs<'_> {
        ResolvePathInnerArgs {
            context: self.context,
            original_scope_path: self.original_scope_path,
            qself: self.qself,
            path: self.path,
            namespace: self.namespace,
            path_context: self.path_context,
            binding_frames: self.binding_frames,
            error_level: self.error_level,
        }
    }
}

#[derive(Debug, Clone)]
enum ResolutionPos {
    Scope(ScopePath),
    Type(Type),
    Trait(TraitInstance),
}

impl ResolutionPos {
    pub fn description_for_error(&self) -> String {
        match self {
            ResolutionPos::Scope(scope_path) => format!("`{}`", scope_path),
            ResolutionPos::Type(type_) => type_.description_for_error(),
            ResolutionPos::Trait(trait_instance) => trait_instance.description_for_error(),
        }
    }
}

fn resolve_path_inner(args: ResolvePathInnerArgs, stage: ResolveStage) -> Result<ResolvedPath> {
    let ResolvePathInnerArgs {
        context,
        original_scope_path,
        qself,
        path,
        namespace,
        path_context,
        binding_frames,
        error_level,
    } = args;
    let mut pos = ResolutionPos::Scope(original_scope_path.clone());

    // Allowed path forms with `super`:
    // * `self::super::super::...`
    // * `super::super::...`
    // Following a regular path segment with `super` is not allowed.
    let mut super_allowed = true;

    let segment_count = path.segments.len();
    if path.segments.is_empty() {
        bail!(ErrorLevel::Detailed, "cannot resolve empty path");
    }

    let qself_type = if let Some(qself) = qself {
        let qself_type = syn_type_to_type_with_binding_frames(
            context,
            original_scope_path,
            &qself.ty,
            binding_frames,
            args.path_context,
            error_level,
        )?;
        if qself.position == 0 {
            // position = 0: `<Vec<T>>::AssociatedItem`
            pos = ResolutionPos::Type(qself_type.clone());
            super_allowed = false;
        } else {
            // e.g. position = 3: `<Vec<T> as a::b::Trait>::AssociatedItem`
            let trait_path = syn::Path {
                leading_colon: path.leading_colon.clone(),
                segments: path.segments.iter().take(qself.position).cloned().collect(),
            };
            let trait_ = resolve_path_as_trait(
                context,
                binding_frames,
                original_scope_path,
                &trait_path,
                &qself_type,
                args.path_context,
                error_level,
            )?;
            pos = ResolutionPos::Trait(trait_);
            super_allowed = false;
        }
        Some(qself_type)
    } else {
        None
    };
    let num_skip = qself.as_ref().map_or(0, |qself| qself.position);

    for (segment_index, segment) in path.segments.iter().enumerate().skip(num_skip) {
        let is_last_segment = segment_index + 1 == segment_count;
        let ctx = SegmentContext {
            interpreter: context,
            error_level,
            path_context,
            path,
            original_scope_path,
            final_namespace: namespace,
            // Always use type namespace for all segments except the last one.
            segment_namespace: if !is_last_segment || namespace == NamespaceKind::Type {
                NamespaceKind::Type
            } else {
                namespace
            },
            segment,
            is_first_segment: segment_index == 0 && qself.is_none(),
            is_last_segment,
            stage,
            qself,
            qself_type: qself_type.as_ref(),
            binding_frames,
        };

        let mut resolved = match segment.ident.to_string().as_str() {
            "crate" => {
                // `crate` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(ctx.is_first_segment, segment, error_level)?;
                // `::crate` is not allowed.
                ensure_no_leading_colon(path, segment, error_level)?;
                // `super` is not allowed after `crate`.
                super_allowed = false;
                ResolvedPath::TypeNamespaceItem(TypeNamespaceItemKind::Module(
                    original_scope_path.package_root(),
                ))
            }
            "self" => {
                // `self` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(ctx.is_first_segment, segment, error_level)?;
                // `::self` is not allowed.
                ensure_no_leading_colon(path, segment, error_level)?;
                // `super` is allowed after `self` (super_allowed stays at true).
                if ctx.segment_namespace == NamespaceKind::Type {
                    ResolvedPath::TypeNamespaceItem(TypeNamespaceItemKind::Module(
                        original_scope_path.current_module_or_root(),
                    ))
                } else {
                    bail!(expected_x_got_y_error(
                        ErrorId::ExpectedValue,
                        "value",
                        "module `self`",
                        ctx.path,
                        error_level
                    ));
                }
            }
            "Self" => {
                // `Self` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(ctx.is_first_segment, segment, error_level)?;
                // `::Self` is not allowed.
                ensure_no_leading_colon(path, segment, error_level)?;
                // `super` is not allowed after `Self`.
                super_allowed = false;
                match path_context {
                    PathContext::Declaration | PathContext::Expression => {}
                    PathContext::Import => bail!(Error::new(
                        ErrorId::UnresolvedImport,
                        ctx.segment,
                        "`Self` cannot be used in imports",
                        "cannot use `Self` in imports",
                        error_level
                    )),
                    PathContext::VisibilitySpecifier => bail!(Error::new(
                        ErrorId::IncorrectVisibility,
                        ctx.segment,
                        "`Self` cannot be used in a visibility specifier",
                        "cannot use `Self` in a visibility specifier",
                        error_level
                    )),
                }
                resolve_self_type_segment(ctx)?
            }
            "super" => {
                // `::super` is not allowed.
                ensure_no_leading_colon(path, segment, error_level)?;
                // `super` is allowed after another `super` (super_allowed stays at true).
                resolve_super_segment(pos.clone(), super_allowed, ctx)?
            }
            _ => {
                // Regular identifier segment.
                super_allowed = false;
                if ctx.is_first_segment && path.leading_colon.is_some() {
                    let package_id = original_scope_path.package_id();
                    if let Some(dep_package_id) = ctx
                        .interpreter
                        .scopes
                        .extern_prelude(package_id)?
                        .get(&ctx.segment.ident)
                    {
                        ResolvedPath::TypeNamespaceItem(TypeNamespaceItemKind::Module(
                            ScopePath::new_package_root(dep_package_id.clone()),
                        ))
                    } else {
                        bail!(Error::new(
                            ErrorId::UnresolvedName,
                            &ctx.segment,
                            format!(
                                "could not find `{}` in the list of imported crates",
                                ctx.segment.ident
                            ),
                            "not found",
                            error_level,
                        ));
                    }
                } else {
                    resolve_regular_segment(context, &pos, ctx)?
                }
            }
        };

        if !ctx.segment.arguments.is_empty() {
            resolved = match &resolved {
                ResolvedPath::TypeNamespaceItem(item) => match item {
                    TypeNamespaceItemKind::Enum(item) => {
                        let new_args = parse_generic_args(&ctx, item.type_params())?;
                        ResolvedPath::Type(Type::Enum(EnumType::new(
                            item.enum_scope_path().clone(),
                            new_args,
                        )))
                    }
                    TypeNamespaceItemKind::EnumVariant(item) => {
                        let arguments = parse_generic_args(&ctx, item.enum_generics())?;
                        ResolvedPath::EnumVariant(ResolvedEnumVariantItem {
                            item: item.clone(),
                            type_: EnumType::new(item.path().enum_scope.clone(), arguments),
                        })
                    }
                    TypeNamespaceItemKind::Struct(item) => {
                        let new_args = parse_generic_args(&ctx, item.generics())?;
                        ResolvedPath::Type(Type::Struct(StructType::new(
                            item.struct_scope_path().clone(),
                            new_args,
                        )))
                    }
                    TypeNamespaceItemKind::Union(_) => {
                        bail!(unsupported(segment, "union generic arguments", error_level));
                    }
                    TypeNamespaceItemKind::ExternCrate(_)
                    | TypeNamespaceItemKind::Module(_)
                    | TypeNamespaceItemKind::PrimitiveType(_) => {
                        return Err(generics_not_allowed_err(
                            ctx.segment,
                            &resolved.description_for_error(),
                            error_level,
                        ));
                    }
                    TypeNamespaceItemKind::Trait(item) => {
                        let arguments = parse_generic_args(&ctx, item.explicit_generics())?;
                        ResolvedPath::Trait(TraitInstance {
                            trait_: item.clone(),
                            arguments,
                        })
                    }
                    TypeNamespaceItemKind::TraitAlias(_) => {
                        bail!(unsupported(
                            segment,
                            "trait alias generic arguments",
                            error_level
                        ));
                    }
                    TypeNamespaceItemKind::TypeAlias(_scope_path) => {
                        bail!(unsupported(
                            segment,
                            "type alias generic arguments",
                            error_level
                        ));
                    }
                },
                ResolvedPath::ValueNamespaceItem(item) => {
                    let params = item.type_params(context)?;
                    let arguments = parse_generic_args(&ctx, params.params())?;

                    match item {
                        ValueNamespaceItemKind::Function(item) => {
                            let mapping = params.create_mapping(&arguments)?;
                            ResolvedPath::Function(
                                item.definition(context, error_level)?.substitute_params(
                                    context,
                                    &ctx.segment.arguments.span(),
                                    &mapping,
                                    error_level,
                                )?,
                            )
                        }
                        ValueNamespaceItemKind::Struct(item) => ResolvedPath::Type(Type::Struct(
                            StructType::new(item.struct_scope_path().clone(), arguments),
                        )),
                        ValueNamespaceItemKind::Variant(item) => {
                            ResolvedPath::EnumVariantValue(ResolvedEnumVariantValueItem {
                                item: item.clone(),
                                type_: EnumType::new(item.path().enum_scope.clone(), arguments),
                            })
                        }
                        ValueNamespaceItemKind::Const(_) | ValueNamespaceItemKind::Static(_) => {
                            // `parse_generic_args` can only succeed if no type params were supplied,
                            // so there is nothing to change.
                            resolved.clone()
                        }
                    }
                }
                ResolvedPath::ImplItem(item) => {
                    let params = item
                        .type_params()
                        .map(|params| params.params())
                        .unwrap_or_default();
                    let arguments = parse_generic_args(&ctx, params)?;

                    match item {
                        ImplItemDefinition::Method(method) => {
                            let mapping =
                                method.as_function().generics().create_mapping(&arguments)?;
                            let new_method = method.substitute_params(
                                context,
                                &ctx.segment.arguments.span(),
                                &mapping,
                                error_level,
                            )?;
                            ResolvedPath::ImplItem(ImplItemDefinition::Method(new_method))
                        }
                        ImplItemDefinition::Const(_) => {
                            // `parse_generic_args` can only succeed if no type params were supplied,
                            // so there is nothing to change.
                            resolved.clone()
                        }
                        ImplItemDefinition::Type(type_) => {
                            let mapping = type_.type_params().create_mapping(&arguments)?;
                            let new_type = type_.substitute_params(
                                context,
                                &ctx.segment.arguments.span(),
                                &mapping,
                                error_level,
                            )?;
                            ResolvedPath::ImplItem(ImplItemDefinition::Type(new_type))
                        }
                    }
                }
                ResolvedPath::SelfValue(_) => {
                    bail!(Error::new(
                        ErrorId::InvalidNumberOfGenericArguments,
                        &ctx.segment.arguments,
                        "type arguments are not allowed on self constructor",
                        "not allowed on self constructor",
                        error_level,
                    ));
                }
                ResolvedPath::MacroNamespaceItem(_) => {
                    bail!(unsupported(segment, "macro generic arguments", error_level));
                }
                ResolvedPath::Type(_)
                | ResolvedPath::Trait(_)
                | ResolvedPath::EnumVariant(_)
                | ResolvedPath::EnumVariantValue(_) => {
                    bail!(
                        ErrorLevel::Detailed,
                        format!("unexpected generic arguments on {resolved:?}")
                    )
                }
                ResolvedPath::Function(_) => bail!(
                    ErrorLevel::Detailed,
                    format!(
                        "unexpected generic arguments on {resolved:?} (already applied arguments)"
                    )
                ),
            };
        }

        if ctx.is_last_segment {
            return Ok(resolved);
        } else {
            pos = match &resolved {
                ResolvedPath::TypeNamespaceItem(item) => match item {
                    TypeNamespaceItemKind::ExternCrate(package_id) => {
                        ResolutionPos::Scope(ScopePath::new_package_root(package_id.clone()))
                    }
                    TypeNamespaceItemKind::Module(scope_path) => {
                        ResolutionPos::Scope(scope_path.clone())
                    }
                    TypeNamespaceItemKind::Enum(item) => {
                        ResolutionPos::Scope(item.enum_scope_path().clone())
                    }
                    TypeNamespaceItemKind::Struct(item) => {
                        ResolutionPos::Scope(item.struct_scope_path().clone())
                    }
                    TypeNamespaceItemKind::Union(scope_path) => {
                        ResolutionPos::Scope(scope_path.clone())
                    }
                    TypeNamespaceItemKind::Trait(item) => {
                        ResolutionPos::Scope(item.trait_path().clone().into())
                    }
                    TypeNamespaceItemKind::TraitAlias(scope_path) => {
                        ResolutionPos::Scope(scope_path.clone())
                    }
                    TypeNamespaceItemKind::TypeAlias(scope_path) => {
                        ResolutionPos::Scope(scope_path.clone())
                    }
                    TypeNamespaceItemKind::EnumVariant(variant) => {
                        let next_segment = &path.segments[segment_index + 1];
                        bail!(Error::new(
                            ErrorId::DescendIntoEnumVariant,
                            &next_segment.ident,
                            format!(
                                "cannot find `{}` in enum variant `{}`",
                                next_segment.ident,
                                variant.path(),
                            ),
                            "cannot descend into enum variant",
                            error_level,
                        ));
                    }
                    TypeNamespaceItemKind::PrimitiveType(type_) => {
                        if let Some(scope_path) = type_.type_scope_path() {
                            ResolutionPos::Scope(scope_path.clone())
                        } else {
                            ResolutionPos::Type(type_.clone())
                        }
                    }
                },
                ResolvedPath::EnumVariant(variant) => {
                    let next_segment = &path.segments[segment_index + 1];
                    bail!(Error::new(
                        ErrorId::DescendIntoEnumVariant,
                        &next_segment.ident,
                        format!(
                            "cannot find `{}` in {}",
                            next_segment.ident,
                            variant.description_for_error(),
                        ),
                        "cannot descend into enum variant",
                        error_level,
                    ));
                }
                ResolvedPath::EnumVariantValue(variant) => {
                    let next_segment = &path.segments[segment_index + 1];
                    bail!(Error::new(
                        ErrorId::DescendIntoEnumVariant,
                        &next_segment.ident,
                        format!(
                            "cannot find `{}` in {}",
                            next_segment.ident,
                            variant.description_for_error(),
                        ),
                        "cannot descend into enum variant",
                        error_level,
                    ));
                }
                ResolvedPath::ValueNamespaceItem(_)
                | ResolvedPath::MacroNamespaceItem(_)
                | ResolvedPath::Function(_)
                | ResolvedPath::ImplItem(_)
                | ResolvedPath::SelfValue(_) => bail!(
                    ErrorLevel::Detailed,
                    "expected ResolvedPath::TypeNamespaceItem for all segments except the last one"
                ),
                ResolvedPath::Type(type_) => ResolutionPos::Type(type_.clone()),
                ResolvedPath::Trait(trait_) => ResolutionPos::Trait(trait_.clone()),
            };
        }
    }
    unreachable!()
}

fn parse_generic_args(ctx: &SegmentContext, item_generics: &[TypeParameter]) -> Result<Vec<Type>> {
    let error_level = ctx.error_level;
    let arguments = match &ctx.segment.arguments {
        syn::PathArguments::None => bail!(ctx.error_level, "unexpected empty generics"),
        syn::PathArguments::AngleBracketed(arguments) => arguments,
        syn::PathArguments::Parenthesized(_) => {
            bail!(ctx.error_level, "unexpected parenthesized generics")
        }
    };
    let mut type_arguments = Vec::new();
    for argument in &arguments.args {
        match argument {
            syn::GenericArgument::Type(type_) => type_arguments.push(type_),
            // Ignore unsupported args for now.
            syn::GenericArgument::Lifetime(_)
            | syn::GenericArgument::Const(_)
            | syn::GenericArgument::AssocType(_)
            | syn::GenericArgument::AssocConst(_)
            | syn::GenericArgument::Constraint(_) => {}
            _ => {}
        }
    }
    let min_generics = item_generics
        .iter()
        .filter(|t| t.default().is_none())
        .count();
    let max_generics = item_generics.len();
    if type_arguments.len() < min_generics || type_arguments.len() > max_generics {
        bail!(Error::new(
            ErrorId::InvalidNumberOfGenericArguments,
            arguments,
            format!(
                "expected {} type arguments, provided {}",
                if min_generics == max_generics {
                    format!("{min_generics}")
                } else {
                    format!("from {min_generics} to {max_generics}")
                },
                type_arguments.len()
            ),
            "invalid number of generic arguments",
            error_level,
        ));
    }
    let mut new_types = Vec::new();
    for zipped in type_arguments.iter().zip_longest(item_generics) {
        let param_value = match zipped {
            EitherOrBoth::Both(arg, _) | EitherOrBoth::Left(arg) => {
                syn_type_to_type_with_binding_frames(
                    ctx.interpreter,
                    ctx.original_scope_path,
                    arg,
                    ctx.binding_frames,
                    ctx.path_context,
                    error_level,
                )?
            }
            EitherOrBoth::Right(param) => syn_type_to_type_with_binding_frames(
                ctx.interpreter,
                param.declaration_scope_path(),
                param
                    .default()
                    .context(ctx.error_level, "expected param with default value")?,
                ctx.binding_frames,
                PathContext::Declaration,
                error_level,
            )?,
        };

        new_types.push(param_value);
    }
    Ok(new_types)
}
