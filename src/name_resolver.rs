use {
    crate::{
        PackageId,
        binding::BindingFrameKind,
        context::InterpreterContext,
        definitions::{
            EnumItem, EnumVariantItem, GenericTypeParameter, ImplItem, InherentImplItemKind,
            StructItem, TraitImplItem, TraitImplItemDefinition, TraitInstance, TraitItem,
        },
        error::{Error, ErrorId, unsupported},
        executor::{syn_type_to_type, syn_type_to_type_with_self_type},
        namespace::{
            MacroNamespaceItem, NamespaceKind, TypeNamespaceItemKind, ValueNamespaceItemKind,
        },
        scope::{Scope, ScopeKind},
        scope_path::{EnumVariantPath, ScopePath, ScopePathComponent},
        type_::{EnumType, StructType, Type, TypeHint},
        value::ValueBox,
    },
    anyhow::{Context, bail, ensure, format_err},
    itertools::{EitherOrBoth, Itertools},
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{collections::HashSet, fmt::Write},
    syn::spanned::Spanned,
};

#[derive(Debug, Clone, Copy)]
pub enum PathContext {
    Regular,
    Import,
    VisibilitySpecifier,
}

pub fn resolve_path_as_enum_variant(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<EnumVariantPath> {
    let resolved = resolve_path(
        context,
        from_scope_path,
        None,
        path,
        NamespaceKind::Type,
        PathContext::Regular,
    )?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            ResolvedTypeNamespaceItem::EnumVariant(item) => Ok(item.item.path),
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedEnumVariant,
                "enum variant",
                &resolved.description_for_error(),
                path,
            )),
        },
        ResolvedPath::ValueNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => {
            bail!("requested resolve path for Type, got {resolved:?}");
        }
    }
}

fn self_type(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
) -> anyhow::Result<Option<Type>> {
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
    from_scope_path: &ScopePath,
    path: &syn::Path,
    self_type: Option<&Type>,
) -> anyhow::Result<Type> {
    let result = resolve_path_as_type_inner(
        context,
        from_scope_path,
        path,
        ResolveStage::Normal,
        self_type,
    );

    if result.is_err() && use_lang_prelude_fallback(path, NamespaceKind::Type) {
        return resolve_path_as_type_inner(
            context,
            from_scope_path,
            path,
            ResolveStage::LangPreludeFallback,
            self_type,
        );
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
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
    stage: ResolveStage,
    self_type: Option<&Type>,
) -> anyhow::Result<Type> {
    let resolved = resolve_path_inner(ResolvePathInnerArgs {
        context,
        original_scope_path: from_scope_path,
        qself: None,
        path,
        namespace: NamespaceKind::Type,
        path_context: PathContext::Regular,
        stage,
        self_type_override: self_type,
    })?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            ResolvedTypeNamespaceItem::Enum(item) => Ok(Type::Enum(item.to_type())),
            ResolvedTypeNamespaceItem::Struct(item) => Ok(Type::Struct(item.to_type())),
            ResolvedTypeNamespaceItem::Union(_scope_path) => Err(unsupported(path, "union").into()),
            ResolvedTypeNamespaceItem::OtherType(type_) => Ok(type_),
            ResolvedTypeNamespaceItem::TypeAlias(_) => Err(unsupported(path, "type alias").into()),
            ResolvedTypeNamespaceItem::TypeParameter(param) => Ok(Type::GenericParameter(param)),
            ResolvedTypeNamespaceItem::ExternCrate(_)
            | ResolvedTypeNamespaceItem::Module(_)
            | ResolvedTypeNamespaceItem::Trait(_)
            | ResolvedTypeNamespaceItem::TraitAlias(_)
            | ResolvedTypeNamespaceItem::EnumVariant { .. } => Err(expected_x_got_y_error(
                ErrorId::ExpectedType,
                "type",
                &resolved.description_for_error(),
                path,
            )),
        },
        ResolvedPath::ValueNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => {
            bail!("requested resolve path for Type, got {resolved:?}");
        }
    }
}

pub fn resolve_path_as_module(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
    path_context: PathContext,
) -> anyhow::Result<ScopePath> {
    let resolved = resolve_path(
        context,
        from_scope_path,
        None,
        path,
        NamespaceKind::Type,
        path_context,
    )?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            ResolvedTypeNamespaceItem::Module(path) => Ok(path),
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedModule,
                "module",
                &resolved.description_for_error(),
                path,
            )),
        },
        ResolvedPath::ValueNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => {
            bail!("requested resolve path for Type, got {resolved:?}");
        }
    }
}

pub enum StructVariantOrUnion {
    Struct(ScopePath),
    EnumVariant(EnumVariantPath),
    // Unions are not supported yet.
}

pub fn resolve_path_as_struct_variant_or_union(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
) -> anyhow::Result<StructVariantOrUnion> {
    let resolved = resolve_path(
        context,
        from_scope_path,
        None,
        path,
        NamespaceKind::Type,
        PathContext::Regular,
    )?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            ResolvedTypeNamespaceItem::Struct(item) => Ok(StructVariantOrUnion::Struct(
                item.item.struct_scope_path().clone(),
            )),
            ResolvedTypeNamespaceItem::EnumVariant(item) => {
                Ok(StructVariantOrUnion::EnumVariant(item.item.path))
            }
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedStructVariantOrUnion,
                "struct, variant or union",
                &resolved.description_for_error(),
                path,
            )),
        },
        ResolvedPath::ValueNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => {
            bail!("requested resolve path for Type, got {resolved:?}");
        }
    }
}

pub fn resolve_path_as_trait(
    context: &InterpreterContext,
    from_scope_path: &ScopePath,
    path: &syn::Path,
    self_type: &Type,
) -> anyhow::Result<TraitInstance> {
    let resolved = resolve_path(
        context,
        from_scope_path,
        None,
        path,
        NamespaceKind::Type,
        PathContext::Regular,
    )?;
    match resolved {
        ResolvedPath::TypeNamespaceItem(resolved) => match resolved {
            ResolvedTypeNamespaceItem::Trait(item) => item.to_trait_instance(context, self_type),
            _ => Err(expected_x_got_y_error(
                ErrorId::ExpectedTrait,
                "trait",
                &resolved.description_for_error(),
                path,
            )),
        },
        ResolvedPath::ValueNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => {
            bail!("requested resolve path for Type, got {resolved:?}");
        }
    }
}

pub fn resolve_path_as_value(
    context: &mut InterpreterContext,
    from_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    type_hint: &TypeHint,
) -> anyhow::Result<ValueBox> {
    // First, check if it matches a local variable.
    if qself.is_none() && path.segments.len() == 1 && path.segments[0].arguments.is_none() {
        let segment = &path.segments[0];
        if !matches!(segment.arguments, syn::PathArguments::None) {
            bail!(unsupported(&segment.arguments, "path arguments"));
        }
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
            if frame.kind() == BindingFrameKind::Function {
                break None;
            }
        };
        if let Some(binding) = binding {
            // TODO: handle place expressions and move semantics
            return Ok(binding.value().clone_handle());
        }
    }

    let resolved = resolve_path(
        context,
        from_scope_path,
        qself,
        path,
        NamespaceKind::Value,
        PathContext::Regular,
    )?;
    match resolved {
        ResolvedPath::ValueNamespaceItem(resolved) => match resolved {
            ResolvedValueNamespaceItem::SelfValue(value) => Ok(value),
            ResolvedValueNamespaceItem::Item(item) => match item {
                ValueNamespaceItemKind::Method(item) => Ok(item.resolved(context)?.as_value()),
                ValueNamespaceItemKind::Function(item) => Ok(item.definition(context)?.as_value()),
                ValueNamespaceItemKind::Struct(item) => {
                    let value = item
                        .definition(context)?
                        .as_value(type_hint)
                        .context("invalid value namespace item for struct")?;
                    Ok(value)
                }
                ValueNamespaceItemKind::Variant(item) => item
                    .definition(context)?
                    .as_value(type_hint)
                    .context("invalid value namespace item for variant"),
                ValueNamespaceItemKind::Const(item) => item.definition(context)?.evaluate(context),
                ValueNamespaceItemKind::Static(_) => Err(unsupported(path, "static item").into()),
            },
            ResolvedValueNamespaceItem::TraitImplItem(item) => {
                match item.trait_impl.resolved(context)?.item(&item.ident)? {
                    TraitImplItemDefinition::Method(definition) => Ok(definition.as_value()),
                    TraitImplItemDefinition::Const(definition) => definition.evaluate(context),
                }
            }
        },
        ResolvedPath::TypeNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => {
            bail!("requested resolve path for Value, got {resolved:?}");
        }
    }
}

fn expected_x_got_y_error(
    error_id: ErrorId,
    expected: &str,
    found: &str,
    path: &syn::Path,
) -> anyhow::Error {
    Error::new(
        error_id,
        path,
        format!("expected {expected}, found {found}"),
        format!("not a {expected}"),
    )
    .into()
}

#[derive(Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
#[allow(
    clippy::enum_variant_names,
    reason = "just Type as variant name would be confusing because it's not just types"
)]
pub enum ResolvedPath {
    TypeNamespaceItem(ResolvedTypeNamespaceItem),
    ValueNamespaceItem(ResolvedValueNamespaceItem),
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
    TypeNamespaceItem(ResolvedTypeNamespaceItem),
    ValueNamespaceItem(ValueNamespaceItemKind),
    MacroNamespaceItem(MacroNamespaceItem),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ResolvedTypeNamespaceItem {
    ExternCrate(PackageId),
    Module(ScopePath),
    Enum(ResolvedEnumItem),
    Struct(ResolvedStructItem),
    Union(ScopePath),
    OtherType(Type),
    Trait(ResolvedTraitItem),
    TraitAlias(ScopePath),
    TypeAlias(ScopePath),
    EnumVariant(ResolvedEnumVariantItem),
    TypeParameter(GenericTypeParameter),
}

impl ResolvedTypeNamespaceItem {
    pub fn from_item_without_generics(item: TypeNamespaceItemKind) -> Self {
        match item {
            TypeNamespaceItemKind::ExternCrate(package_id) => Self::ExternCrate(package_id),
            TypeNamespaceItemKind::Module(scope_path) => Self::Module(scope_path),
            TypeNamespaceItemKind::Enum(item) => Self::Enum(ResolvedEnumItem {
                item,
                arguments: None,
            }),
            TypeNamespaceItemKind::Struct(item) => Self::Struct(ResolvedStructItem {
                item,
                arguments: None,
            }),
            TypeNamespaceItemKind::Union(scope_path) => Self::Union(scope_path),
            TypeNamespaceItemKind::PrimitiveType(type_) => Self::OtherType(type_),
            TypeNamespaceItemKind::Trait(item) => Self::Trait(ResolvedTraitItem {
                item,
                arguments: None,
            }),
            TypeNamespaceItemKind::TraitAlias(scope_path) => Self::TraitAlias(scope_path),
            TypeNamespaceItemKind::TypeAlias(scope_path) => Self::TypeAlias(scope_path),
            TypeNamespaceItemKind::EnumVariant(enum_variant_item) => {
                Self::EnumVariant(ResolvedEnumVariantItem {
                    item: enum_variant_item,
                    arguments: None,
                })
            }
            TypeNamespaceItemKind::TypeParameter(generic_type_parameter) => {
                Self::TypeParameter(generic_type_parameter)
            }
        }
    }

    pub fn from_type(context: &InterpreterContext, type_: &Type) -> anyhow::Result<Self> {
        match type_ {
            Type::Struct(struct_) => {
                let Some((parent_scope_path, ScopePathComponent::Type(ident))) =
                    struct_.struct_scope_path().split_last()
                else {
                    bail!("invalid struct path: {struct_:?}");
                };
                let item = context
                    .scopes
                    .get(&parent_scope_path)?
                    .type_namespace
                    .get(&ident)
                    .context("missing item")?
                    .kind
                    .as_struct()
                    .context("item kind mismatch")?
                    .clone();

                Ok(Self::Struct(ResolvedStructItem {
                    item,
                    arguments: Some(struct_.generics().to_vec()),
                }))
            }
            Type::Enum(enum_) => {
                let Some((parent_scope_path, ScopePathComponent::Type(ident))) =
                    enum_.enum_scope_path().split_last()
                else {
                    bail!("invalid enum path: {enum_:?}");
                };
                let item = context
                    .scopes
                    .get(&parent_scope_path)?
                    .type_namespace
                    .get(&ident)
                    .context("missing item")?
                    .kind
                    .as_enum()
                    .context("item kind mismatch")?
                    .clone();

                Ok(Self::Enum(ResolvedEnumItem {
                    item,
                    arguments: Some(enum_.generics().to_vec()),
                }))
            }
            other => Ok(Self::OtherType(other.clone())),
        }
    }

    pub fn into_item(self) -> anyhow::Result<TypeNamespaceItemKind> {
        let item = match self {
            ResolvedTypeNamespaceItem::ExternCrate(package_id) => {
                TypeNamespaceItemKind::ExternCrate(package_id)
            }
            ResolvedTypeNamespaceItem::Module(scope_path) => {
                TypeNamespaceItemKind::Module(scope_path)
            }
            ResolvedTypeNamespaceItem::Enum(item) => TypeNamespaceItemKind::Enum(item.item),
            ResolvedTypeNamespaceItem::Struct(item) => TypeNamespaceItemKind::Struct(item.item),
            ResolvedTypeNamespaceItem::Union(scope_path) => {
                TypeNamespaceItemKind::Union(scope_path)
            }
            ResolvedTypeNamespaceItem::OtherType(type_) => match &type_ {
                Type::Bool
                | Type::Char
                | Type::I8
                | Type::I16
                | Type::I32
                | Type::I64
                | Type::I128
                | Type::U8
                | Type::U16
                | Type::U32
                | Type::U64
                | Type::U128
                | Type::ISize
                | Type::USize
                | Type::F32
                | Type::F64
                | Type::UnstableF128
                | Type::UnstableF16
                | Type::Str
                | Type::Never => TypeNamespaceItemKind::PrimitiveType(type_),
                Type::Slice { .. }
                | Type::Unit
                | Type::Enum(_)
                | Type::Struct(_)
                | Type::Fn(_)
                | Type::Ref { .. }
                | Type::RefMut { .. }
                | Type::DeferredDeref { .. }
                | Type::GenericParameter(_) => {
                    bail!("non-primitive type cannot be added to type namespace")
                }
            },
            ResolvedTypeNamespaceItem::Trait(item) => TypeNamespaceItemKind::Trait(item.item),
            ResolvedTypeNamespaceItem::TraitAlias(scope_path) => {
                TypeNamespaceItemKind::TraitAlias(scope_path)
            }
            ResolvedTypeNamespaceItem::TypeAlias(scope_path) => {
                TypeNamespaceItemKind::TypeAlias(scope_path)
            }
            ResolvedTypeNamespaceItem::EnumVariant(item) => {
                TypeNamespaceItemKind::EnumVariant(item.item)
            }
            ResolvedTypeNamespaceItem::TypeParameter(param) => {
                TypeNamespaceItemKind::TypeParameter(param)
            }
        };
        Ok(item)
    }

    pub fn description_for_error(&self) -> String {
        match self {
            ResolvedTypeNamespaceItem::Module(scope_path) => {
                if scope_path.is_package_root() {
                    if scope_path.package_id().display() == "crate" {
                        "crate root module".to_owned()
                    } else {
                        format!("crate `{}`", scope_path.package_id().display())
                    }
                } else {
                    format!("module `{scope_path}`")
                }
            }
            ResolvedTypeNamespaceItem::Struct(item) => item.description_for_error(),
            ResolvedTypeNamespaceItem::Union(scope_path) => format!("union `{scope_path}`"),
            ResolvedTypeNamespaceItem::Enum(item) => item.description_for_error(),
            ResolvedTypeNamespaceItem::OtherType(type_) => {
                format!("`{type_}`")
            }
            ResolvedTypeNamespaceItem::Trait(item) => item.description_for_error(),
            ResolvedTypeNamespaceItem::TraitAlias(scope_path) => {
                format!("trait alias `{}`", scope_path)
            }
            ResolvedTypeNamespaceItem::EnumVariant(item) => {
                format!(
                    "enum variant `{}::{}`",
                    item.item.path.enum_scope, item.item.path.variant
                )
            }
            ResolvedTypeNamespaceItem::ExternCrate(target) => {
                format!("extern crate `{}`", target.display())
            }
            ResolvedTypeNamespaceItem::TypeAlias(scope_path) => {
                format!("type alias {scope_path}")
            }
            ResolvedTypeNamespaceItem::TypeParameter(item) => {
                format!("type parameter `{}`", item.ident())
            }
        }
    }
}

#[derive(Debug)]
pub enum ResolvedValueNamespaceItem {
    Item(ValueNamespaceItemKind),
    TraitImplItem(TraitImplItem),
    SelfValue(ValueBox),
}

impl PartialEq for ResolvedValueNamespaceItem {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Item(l0), Self::Item(r0)) => l0 == r0,
            (Self::SelfValue(_), Self::SelfValue(_)) => false,
            _ => false,
        }
    }
}

impl ResolvedValueNamespaceItem {
    pub fn description_for_error(&self) -> String {
        match self {
            ResolvedValueNamespaceItem::Item(item) => item.description_for_error(),
            ResolvedValueNamespaceItem::SelfValue(_) => "Self value".into(),
            ResolvedValueNamespaceItem::TraitImplItem(item) => item.description_for_error(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedEnumItem {
    pub item: EnumItem,
    pub arguments: Option<Vec<Type>>,
}

impl ResolvedEnumItem {
    pub fn to_type(&self) -> EnumType {
        EnumType::new(
            self.item.enum_scope_path().clone(),
            self.arguments.clone().unwrap_or_else(|| {
                self.item
                    .generics()
                    .iter()
                    .cloned()
                    .map(Type::GenericParameter)
                    .collect()
            }),
        )
    }

    pub fn description_for_error(&self) -> String {
        let mut out = self.item.enum_scope_path().to_string();
        if let Some(arguments) = &self.arguments
            && !arguments.is_empty()
        {
            write!(out, "<{}>", arguments.iter().format(", ")).unwrap();
        }
        format!("struct `{out}`")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedTraitItem {
    pub item: TraitItem,
    pub arguments: Option<Vec<Type>>,
}

impl ResolvedTraitItem {
    pub fn description_for_error(&self) -> String {
        let mut out = self.item.trait_path().to_string();
        if let Some(arguments) = &self.arguments
            && !arguments.is_empty()
        {
            write!(out, "<{}>", arguments.iter().format(", ")).unwrap();
        }
        format!("trait `{out}`")
    }

    pub fn to_trait_instance(
        &self,
        context: &InterpreterContext,
        self_type: &Type,
    ) -> anyhow::Result<TraitInstance> {
        Ok(TraitInstance {
            arguments: if let Some(args) = &self.arguments {
                args.to_vec()
            } else {
                let mut args = Vec::new();
                for param in self.item.explicit_generics() {
                    let arg = if let Some(default) = param.default() {
                        syn_type_to_type_with_self_type(
                            context,
                            &self.item.trait_path().clone().into(),
                            default,
                            Some(self_type),
                        )?
                    } else {
                        Type::GenericParameter(param.clone())
                    };
                    args.push(arg);
                }
                args
            },
            trait_: self.item.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedEnumVariantItem {
    pub item: EnumVariantItem,
    pub arguments: Option<Vec<Type>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedStructItem {
    pub item: StructItem,
    pub arguments: Option<Vec<Type>>,
}

impl ResolvedStructItem {
    pub fn to_type(&self) -> StructType {
        StructType::new(
            self.item.struct_scope_path().clone(),
            self.arguments.clone().unwrap_or_else(|| {
                self.item
                    .generics()
                    .iter()
                    .cloned()
                    .map(Type::GenericParameter)
                    .collect()
            }),
        )
    }

    pub fn description_for_error(&self) -> String {
        let mut out = self.item.struct_scope_path().to_string();
        if let Some(arguments) = &self.arguments
            && !arguments.is_empty()
        {
            write!(out, "<{}>", arguments.iter().format(", ")).unwrap();
        }
        format!("struct `{out}`")
    }
}

impl ResolvedPath {
    pub fn description_for_error(&self) -> String {
        match self {
            ResolvedPath::TypeNamespaceItem(item) => item.description_for_error(),
            ResolvedPath::ValueNamespaceItem(item) => item.description_for_error(),
            ResolvedPath::MacroNamespaceItem(item) => item.description_for_error(),
        }
    }
}

fn ensure_no_leading_colon(
    path: &syn::Path,
    first_segment: &syn::PathSegment,
) -> anyhow::Result<()> {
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
        ));
    }
    Ok(())
}

fn generics_not_allowed_err(segment: &syn::PathSegment, what: &str) -> anyhow::Error {
    let args_text = match &segment.arguments {
        syn::PathArguments::None => return format_err!("unexpected empty path arguments"),
        syn::PathArguments::AngleBracketed(args) => {
            let Some(arg) = args.args.first() else {
                return format_err!("unexpected empty path arguments");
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
                _ => "generic arguments",
            }
        }
        syn::PathArguments::Parenthesized(_) => "type arguments",
    };
    Error::new(
        ErrorId::GenericArgumentsNotAllowed,
        &segment.arguments,
        format!("{args_text} are not allowed on {what}"),
        "not allowed",
    )
    .into()
}

fn ensure_keyword_is_first_segment(
    is_first_segment: bool,
    segment: &syn::PathSegment,
) -> anyhow::Result<()> {
    if !is_first_segment {
        bail!(Error::new(
            ErrorId::KeywordNotAtStartOfPath,
            &segment.ident,
            format!(
                "`{}` in paths can only be used in start position",
                segment.ident
            ),
            "invalid path",
        ));
    }
    Ok(())
}

fn unresolved_name_error(scope_path: &ScopePath, ctx: SegmentContext<'_>) -> anyhow::Error {
    Error::new(
        ErrorId::UnresolvedNameInPath,
        &ctx.segment.ident,
        if ctx.is_first_segment {
            format!("cannot find `{}` in current scope", ctx.segment.ident)
        } else {
            format!("cannot find `{}` in `{}`", ctx.segment.ident, scope_path)
        },
        "not found",
    )
    .into()
}

/// Per-segment context.
#[derive(Clone, Copy)]
struct SegmentContext<'a> {
    interpreter: &'a InterpreterContext,
    /// The whole path being resolved (used for error reporting).
    path: &'a syn::Path,
    /// What kind of item the caller is looking up.
    namespace: NamespaceKind,
    /// The current segment.
    segment: &'a syn::PathSegment,
    is_first_segment: bool,
    is_last_segment: bool,
    /// Scope that contains the original path (for visibility resolution).
    original_scope_path: &'a ScopePath,

    stage: ResolveStage,

    qself_type: Option<&'a Type>,
    qself: Option<&'a syn::QSelf>,
    previous_resolved_item: &'a Option<ResolvedPath>,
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
        "bool" => Type::Bool,
        "char" => Type::Char,
        "i8" => Type::I8,
        "i16" => Type::I16,
        "i32" => Type::I32,
        "i64" => Type::I64,
        "i128" => Type::I128,
        "isize" => Type::ISize,
        "u8" => Type::U8,
        "u16" => Type::U16,
        "u32" => Type::U32,
        "u64" => Type::U64,
        "u128" => Type::U128,
        "usize" => Type::USize,
        "f32" => Type::F32,
        "f64" => Type::F64,
        "f128" => Type::UnstableF128,
        "f16" => Type::UnstableF16,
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

/// Try to resolve the current segment against the namespaces of `scope` (and
/// the builtin type prelude). Returns `Ok(Some(_))` on success, `Ok(None)` if
/// the name isn't here (caller may walk to a parent scope), or an error if
/// the name was found but didn't fit `ctx.lookup_query`.
fn lookup_segment_in_scope(
    scope: &Scope,
    ctx: SegmentContext<'_>,
    lookup_type: LookupType,
    visited_scopes: &mut HashSet<ScopePath>,
) -> anyhow::Result<Option<ResolvedPath>> {
    // Always use type namespace for all segments except the last one.
    let use_type_namespace = !ctx.is_last_segment || ctx.namespace == NamespaceKind::Type;
    match lookup_type {
        LookupType::Regular => {
            if use_type_namespace {
                if ctx.is_first_segment
                    && let Some(param) = scope.find_generic_param(&ctx.segment.ident)
                {
                    return Ok(Some(ResolvedPath::TypeNamespaceItem(
                        ResolvedTypeNamespaceItem::TypeParameter(param.clone()),
                    )));
                } else if let Some(item) = scope.type_namespace.get(&ctx.segment.ident) {
                    if item.visibility.is_visible_in(ctx.original_scope_path) {
                        return Ok(Some(ResolvedPath::TypeNamespaceItem(
                            ResolvedTypeNamespaceItem::from_item_without_generics(
                                item.kind.clone(),
                            ),
                        )));
                    }
                }
            } else {
                match ctx.namespace {
                    NamespaceKind::Type => unreachable!("handled above"),
                    NamespaceKind::Value => {
                        if let Some(item) = scope.value_namespace.get(&ctx.segment.ident) {
                            if item.visibility.is_visible_in(ctx.original_scope_path) {
                                return Ok(Some(ResolvedPath::ValueNamespaceItem(
                                    ResolvedValueNamespaceItem::Item(item.kind.clone()),
                                )));
                            }
                        }
                        if let Some(ResolvedPath::TypeNamespaceItem(item)) =
                            ctx.previous_resolved_item
                        {
                            let type_ = match item {
                                ResolvedTypeNamespaceItem::Enum(item) => {
                                    Some(Type::Enum(item.to_type()))
                                }
                                ResolvedTypeNamespaceItem::Struct(item) => {
                                    Some(Type::Struct(item.to_type()))
                                }
                                ResolvedTypeNamespaceItem::OtherType(type_) => Some(type_.clone()),
                                _ => None,
                            };
                            if let Some(type_) = type_
                                && let Some(impl_item) = ctx.interpreter.scopes.associated_item(
                                    &type_,
                                    &ctx.segment.ident,
                                    false,
                                )?
                            {
                                let output = match impl_item {
                                    ImplItem::Inherent(item) => match item.kind {
                                        InherentImplItemKind::Method(item) => {
                                            // TODO: methods are not namespace items?
                                            ResolvedValueNamespaceItem::Item(
                                                ValueNamespaceItemKind::Method(item.clone()),
                                            )
                                        }
                                        InherentImplItemKind::Const(item) => {
                                            ResolvedValueNamespaceItem::Item(
                                                ValueNamespaceItemKind::Const(item.clone()),
                                            )
                                        }
                                    },
                                    ImplItem::Trait(item) => {
                                        ResolvedValueNamespaceItem::TraitImplItem(item)
                                    }
                                };
                                return Ok(Some(ResolvedPath::ValueNamespaceItem(output)));
                            } else if let ResolvedTypeNamespaceItem::Trait(trait_) = item
                                && trait_
                                    .item
                                    .items()
                                    .iter()
                                    .any(|item| item.ident == ctx.segment.ident)
                            {
                                if let Some(qself_type) = ctx.qself_type {
                                    let impl_ = ctx
                                        .interpreter
                                        .scopes
                                        .trait_impl(
                                            qself_type,
                                            &trait_
                                                .to_trait_instance(ctx.interpreter, qself_type)?,
                                        )?
                                        .ok_or_else(|| {
                                            Error::new(
                                                ErrorId::MissingTraitImpl,
                                                &ctx.qself_span(),
                                                format!(
                                                    "{} is not implemented for {}",
                                                    trait_.description_for_error(),
                                                    qself_type.description_for_error(),
                                                ),
                                                "missing trait implementation",
                                            )
                                        })?;
                                    let item = impl_
                                        .item(&ctx.segment.ident)
                                        .context("missing expected item")?;
                                    return Ok(Some(ResolvedPath::ValueNamespaceItem(
                                        ResolvedValueNamespaceItem::TraitImplItem(item),
                                    )));
                                } else {
                                    bail!(unsupported(ctx.path, "path to trait item"));
                                }
                            }
                        }
                    }
                    NamespaceKind::Macro => {
                        if let Some(item) = scope.macro_namespace.get(&ctx.segment.ident) {
                            if item.visibility.is_visible_in(ctx.original_scope_path) {
                                return Ok(Some(ResolvedPath::MacroNamespaceItem(item.clone())));
                            }
                        }
                    }
                }
            }
            Ok(None)
        }
        LookupType::GlobImports => {
            let mut candidates = Vec::new();
            for import in &scope.glob_imports {
                if visited_scopes.insert(import.base_scope.clone()) {
                    let base_scope = ctx.interpreter.scopes.get(&import.base_scope)?;
                    if let Some(output) = lookup_segment_in_scope(
                        base_scope,
                        ctx,
                        LookupType::Regular,
                        visited_scopes,
                    )? {
                        candidates.push((import, output));
                    } else if let Some(output) = lookup_segment_in_scope(
                        base_scope,
                        ctx,
                        LookupType::GlobImports,
                        visited_scopes,
                    )? {
                        candidates.push((import, output));
                    }
                }
            }
            if candidates.len() > 1 {
                if candidates.iter().map(|(_, resolved)| resolved).all_equal() {
                    return Ok(Some(candidates.pop().unwrap().1));
                } else {
                    let mut error = Error::new(
                        ErrorId::AmbiguousGlobImport,
                        &ctx.path,
                        "ambiguous glob import",
                        "ambiguous because of multiple glob imports of a name in the same module",
                    );
                    for (import, resolved) in candidates {
                        error = error.with_detail(
                            &import.span,
                            format!("import of {} here", resolved.description_for_error()),
                        );
                    }
                    Err(error.into())
                }
            } else if let Some((_, resolved)) = candidates.pop() {
                Ok(Some(resolved))
            } else {
                Ok(None)
            }
        }
        LookupType::Preludes => {
            if ctx.stage == ResolveStage::Normal {
                if use_type_namespace {
                    // Search in extern prelude.
                    let package_id = scope.path.package_id();
                    if let Some(dep_package_id) = ctx
                        .interpreter
                        .scopes
                        .extern_prelude(package_id)?
                        .get(&ctx.segment.ident)
                    {
                        return Ok(Some(ResolvedPath::TypeNamespaceItem(
                            ResolvedTypeNamespaceItem::Module(ScopePath::new_package_root(
                                dep_package_id.clone(),
                            )),
                        )));
                    }
                }

                // TODO: depends on edition and dependencies
                let core_prelude_path =
                    ScopePath::parse_std_module_path("core::prelude::rust_2024")?;

                if let Ok(prelude_scope) = ctx.interpreter.scopes.get(&core_prelude_path) {
                    if visited_scopes.insert(core_prelude_path.clone()) {
                        if let Some(output) = lookup_segment_in_scope(
                            prelude_scope,
                            ctx,
                            LookupType::Regular,
                            visited_scopes,
                        )? {
                            return Ok(Some(output));
                        } else if let Some(output) = lookup_segment_in_scope(
                            prelude_scope,
                            ctx,
                            LookupType::GlobImports,
                            visited_scopes,
                        )? {
                            return Ok(Some(output));
                        }
                    }
                }
            }

            if use_type_namespace {
                // Search in language prelude.
                if let Some(builtin_type) = parse_builtin_type(&ctx.segment.ident.to_string()) {
                    let resolved = ResolvedPath::TypeNamespaceItem(
                        ResolvedTypeNamespaceItem::OtherType(builtin_type),
                    );
                    return Ok(Some(resolved));
                }
            }

            Ok(None)
        }
    }
}

/// Resolve a regular identifier path segment by searching `pos` and any
/// enclosing scopes (for the first segment) or just `pos` itself (otherwise).
fn resolve_regular_segment(
    context: &InterpreterContext,
    pos: &ScopePath,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedPath> {
    if ctx.is_first_segment && ctx.stage == ResolveStage::LangPreludeFallback {
        if let Some(output) =
            resolve_regular_segment_stage(context, pos, ctx, LookupType::Preludes)?
        {
            return Ok(output);
        }
        return Err(unresolved_name_error(pos, ctx));
    }

    if let Some(output) = resolve_regular_segment_stage(context, pos, ctx, LookupType::Regular)? {
        return Ok(output);
    }

    if let Some(output) = resolve_regular_segment_stage(context, pos, ctx, LookupType::GlobImports)?
    {
        return Ok(output);
    }

    if ctx.is_first_segment {
        if let Some(output) =
            resolve_regular_segment_stage(context, pos, ctx, LookupType::Preludes)?
        {
            return Ok(output);
        }
    }

    Err(unresolved_name_error(pos, ctx))
}

fn resolve_regular_segment_stage(
    context: &InterpreterContext,
    pos: &ScopePath,
    ctx: SegmentContext<'_>,
    lookup_type: LookupType,
) -> anyhow::Result<Option<ResolvedPath>> {
    if ctx.is_first_segment && ctx.stage == ResolveStage::Normal {
        let mut walker = context.scopes.walker(pos.clone());
        loop {
            let scope = walker.current()?;
            let mut visited_scopes = HashSet::new();
            if let Some(resolved) =
                lookup_segment_in_scope(scope, ctx, lookup_type, &mut visited_scopes)?
            {
                return Ok(Some(resolved));
            }
            // Items brought in scope outside of the current module are not
            // visible inside the module — stop once we've walked up to one.
            if walker.current_path().is_module() || !walker.go_to_parent() {
                return Ok(None);
            }
        }
    } else {
        let scope = context.scopes.get(pos)?;
        let mut visited_scopes = HashSet::new();
        if let Some(resolved) =
            lookup_segment_in_scope(scope, ctx, lookup_type, &mut visited_scopes)?
        {
            Ok(Some(resolved))
        } else {
            Ok(None)
        }
    }
}

fn resolve_super_segment(
    pos: ScopePath,
    super_allowed: bool,
    ctx: SegmentContext<'_>,
) -> anyhow::Result<ResolvedPath> {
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
        ));
    }
    let current_module = if ctx.is_first_segment {
        // Initial scope can be (for example) inside an impl or a function,
        // but the first `super` refers to the parent of the current module.
        pos.current_module_or_root()
    } else {
        // Previous segments could only be `self` or `super`, so
        // `pos` cannot point at anything other than a module or root.
        ensure!(
            pos.is_module() || pos.is_package_root(),
            "unexpected pos while handling super: {pos:?}"
        );
        pos
    };
    let parent = current_module.parent().ok_or_else(|| {
        Error::new(
            ErrorId::TooManySuperInPath,
            &ctx.segment.ident,
            "too many leading `super` keywords",
            "too many `super`",
        )
    })?;
    // Previous module could be nested in another non-module scope, so we
    // need to descend to the module scope again.
    Ok(ResolvedPath::TypeNamespaceItem(
        ResolvedTypeNamespaceItem::Module(parent.current_module_or_root()),
    ))
}

fn resolve_self_type_segment(
    ctx: SegmentContext<'_>,
    self_type_override: Option<&Type>,
) -> anyhow::Result<ResolvedPath> {
    let self_type = if let Some(self_type_override) = self_type_override {
        self_type_override.clone()
    } else {
        self_type(ctx.interpreter, ctx.original_scope_path)?.ok_or_else(|| {
            Error::new(
                ErrorId::UnresolvedName,
                &ctx.segment,
                "cannot find type `Self` in this scope",
                "`Self` is only available in impls, traits, and type definitions",
            )
        })?
    };

    // Always use type namespace for all segments except the last one.
    let use_type_namespace = !ctx.is_last_segment || ctx.namespace == NamespaceKind::Type;
    if use_type_namespace {
        let item = match self_type {
            Type::Enum(type_) => {
                let Some((parent_path, ScopePathComponent::Type(ident))) =
                    type_.enum_scope_path().split_last()
                else {
                    bail!("invalid enum scope path");
                };
                let item = ctx
                    .interpreter
                    .scopes
                    .get(&parent_path)?
                    .type_namespace
                    .get(&ident)
                    .context("invalid enum scope path")?
                    .kind
                    .as_enum()
                    .context("invalid enum scope path")?
                    .clone();
                ResolvedTypeNamespaceItem::Enum(ResolvedEnumItem {
                    item,
                    arguments: Some(type_.generics().to_vec()),
                })
            }
            Type::Struct(struct_) => {
                let Some((parent_path, ScopePathComponent::Type(ident))) =
                    struct_.struct_scope_path().split_last()
                else {
                    bail!("invalid struct scope path");
                };
                let item = ctx
                    .interpreter
                    .scopes
                    .get(&parent_path)?
                    .type_namespace
                    .get(&ident)
                    .context("invalid struct scope path")?
                    .kind
                    .as_struct()
                    .context("invalid struct scope path")?
                    .clone();
                ResolvedTypeNamespaceItem::Struct(ResolvedStructItem {
                    item,
                    arguments: Some(struct_.generics().to_vec()),
                })
            }
            _ => ResolvedTypeNamespaceItem::OtherType(self_type),
        };
        Ok(ResolvedPath::TypeNamespaceItem(item))
    } else {
        match ctx.namespace {
            NamespaceKind::Type => unreachable!("handled above"),
            NamespaceKind::Value => match &self_type {
                Type::Struct(struct_) => {
                    let Some((parent_path, ScopePathComponent::Type(ident))) =
                        struct_.struct_scope_path().split_last()
                    else {
                        bail!("invalid struct scope path");
                    };
                    let item = ctx
                        .interpreter
                        .scopes
                        .get(&parent_path)?
                        .type_namespace
                        .get(&ident)
                        .context("invalid struct scope path")?
                        .kind
                        .as_struct()
                        .context("invalid struct scope path")?;
                    let value = item
                        .definition(ctx.interpreter)?
                        .as_value(&TypeHint::Exact(self_type.clone()))
                        .ok_or_else(|| {
                            expected_x_got_y_error(
                                ErrorId::ExpectedValue,
                                "value",
                                &self_type.description_for_error(),
                                ctx.path,
                            )
                        })?;
                    Ok(ResolvedPath::ValueNamespaceItem(
                        ResolvedValueNamespaceItem::SelfValue(value),
                    ))
                }
                _ => {
                    bail!(expected_x_got_y_error(
                        ErrorId::ExpectedValue,
                        "value",
                        &self_type.description_for_error(),
                        ctx.path
                    ));
                }
            },
            NamespaceKind::Macro => bail!(unsupported(&ctx.segment, "macro")),
        }
    }
}

pub fn resolve_path(
    context: &InterpreterContext,
    original_scope_path: &ScopePath,
    qself: Option<&syn::QSelf>,
    path: &syn::Path,
    namespace: NamespaceKind,
    path_context: PathContext,
) -> anyhow::Result<ResolvedPath> {
    let result = resolve_path_inner(ResolvePathInnerArgs {
        context,
        original_scope_path,
        qself,
        path,
        namespace,
        path_context,
        stage: ResolveStage::Normal,
        self_type_override: None,
    });

    if result.is_err() && qself.is_none() && use_lang_prelude_fallback(path, namespace) {
        return resolve_path_inner(ResolvePathInnerArgs {
            context,
            original_scope_path,
            qself: None,
            path,
            namespace,
            path_context,
            stage: ResolveStage::LangPreludeFallback,
            self_type_override: None,
        });
    }

    result
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ResolveStage {
    Normal,
    LangPreludeFallback,
}

struct ResolvePathInnerArgs<'a> {
    context: &'a InterpreterContext,
    original_scope_path: &'a ScopePath,
    qself: Option<&'a syn::QSelf>,
    path: &'a syn::Path,
    namespace: NamespaceKind,
    path_context: PathContext,
    stage: ResolveStage,
    self_type_override: Option<&'a Type>,
}

fn resolve_path_inner(args: ResolvePathInnerArgs) -> anyhow::Result<ResolvedPath> {
    let ResolvePathInnerArgs {
        context,
        original_scope_path,
        qself,
        path,
        namespace,
        path_context,
        stage,
        self_type_override,
    } = args;
    let mut pos = original_scope_path.clone();

    // Allowed path forms with `super`:
    // * `self::super::super::...`
    // * `super::super::...`
    // Following a regular path segment with `super` is not allowed.
    let mut super_allowed = true;

    let segment_count = path.segments.len();
    if path.segments.is_empty() {
        bail!("cannot resolve empty path");
    }

    let mut previous_resolved_item = None;

    let qself_type = if let Some(qself) = qself {
        let qself_type = syn_type_to_type_with_self_type(
            context,
            original_scope_path,
            &qself.ty,
            self_type_override,
        )?;
        if qself.position == 0 {
            // position = 0: `<Vec<T>>::AssociatedItem`
            previous_resolved_item = Some(ResolvedPath::TypeNamespaceItem(
                ResolvedTypeNamespaceItem::from_type(context, &qself_type)?,
            ));
            // TODO: prevent resolving items from `pos`.
            if let Some(type_scope) = qself_type.type_scope() {
                pos = type_scope;
            }
        } else {
            // e.g. position = 3: `<Vec<T> as a::b::Trait>::AssociatedItem`
            let trait_path = syn::Path {
                leading_colon: path.leading_colon.clone(),
                segments: path.segments.iter().take(qself.position).cloned().collect(),
            };
            let trait_ =
                resolve_path_as_trait(context, original_scope_path, &trait_path, &qself_type)?;
            pos = trait_.trait_.trait_path().clone().into();
            previous_resolved_item = Some(ResolvedPath::TypeNamespaceItem(
                ResolvedTypeNamespaceItem::Trait(ResolvedTraitItem {
                    item: trait_.trait_,
                    arguments: Some(trait_.arguments),
                }),
            ));
        }
        Some(qself_type)
    } else {
        None
    };
    let num_skip = qself.as_ref().map_or(0, |qself| qself.position);

    for (segment_index, segment) in path.segments.iter().enumerate().skip(num_skip) {
        let ctx = SegmentContext {
            interpreter: context,
            path,
            original_scope_path,
            namespace,
            segment,
            is_first_segment: segment_index == 0 && qself.is_none(),
            is_last_segment: segment_index + 1 == segment_count,
            stage,
            qself,
            qself_type: qself_type.as_ref(),
            previous_resolved_item: &previous_resolved_item,
        };

        let mut resolved = match segment.ident.to_string().as_str() {
            "crate" => {
                // `crate` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(ctx.is_first_segment, segment)?;
                // `::crate` is not allowed.
                ensure_no_leading_colon(path, segment)?;
                // `super` is not allowed after `crate`.
                super_allowed = false;
                ResolvedPath::TypeNamespaceItem(ResolvedTypeNamespaceItem::Module(
                    original_scope_path.package_root(),
                ))
            }
            "self" => {
                // `self` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(ctx.is_first_segment, segment)?;
                // `::self` is not allowed.
                ensure_no_leading_colon(path, segment)?;
                // `super` is allowed after `self` (super_allowed stays at true).
                ResolvedPath::TypeNamespaceItem(ResolvedTypeNamespaceItem::Module(
                    original_scope_path.current_module_or_root(),
                ))
            }
            "Self" => {
                // `Self` is not allowed in the middle of path.
                ensure_keyword_is_first_segment(ctx.is_first_segment, segment)?;
                // `::Self` is not allowed.
                ensure_no_leading_colon(path, segment)?;
                // `super` is not allowed after `Self`.
                super_allowed = false;
                match path_context {
                    PathContext::Regular => {}
                    PathContext::Import => bail!(Error::new(
                        ErrorId::UnresolvedImport,
                        ctx.segment,
                        "cannot find `Self` in this scope",
                        "`Self` cannot be used in imports"
                    )),
                    PathContext::VisibilitySpecifier => bail!(Error::new(
                        ErrorId::IncorrectVisibility,
                        ctx.segment,
                        "cannot find `Self` in this scope",
                        "`Self` cannot be used in a visibility specifier"
                    )),
                }
                resolve_self_type_segment(ctx, self_type_override)?
            }
            "super" => {
                // `::super` is not allowed.
                ensure_no_leading_colon(path, segment)?;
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
                        ResolvedPath::TypeNamespaceItem(ResolvedTypeNamespaceItem::Module(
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
                    ResolvedTypeNamespaceItem::Enum(item) => {
                        ensure!(
                            item.arguments.is_none(),
                            "expected item with empty arguments"
                        );
                        let new_args = parse_generic_args(
                            context,
                            original_scope_path,
                            &ctx.segment.arguments,
                            item.item.enum_scope_path(),
                            item.item.generics(),
                        )?;
                        ResolvedPath::TypeNamespaceItem(ResolvedTypeNamespaceItem::Enum(
                            ResolvedEnumItem {
                                item: item.item.clone(),
                                arguments: Some(new_args),
                            },
                        ))
                    }
                    ResolvedTypeNamespaceItem::EnumVariant(item) => {
                        ensure!(
                            item.arguments.is_none(),
                            "expected item with empty arguments"
                        );
                        bail!(unsupported(&ctx.segment.arguments, "generic arguments"));
                    }
                    ResolvedTypeNamespaceItem::Struct(item) => {
                        ensure!(
                            item.arguments.is_none(),
                            "expected item with empty arguments"
                        );
                        let new_args = parse_generic_args(
                            context,
                            original_scope_path,
                            &ctx.segment.arguments,
                            item.item.struct_scope_path(),
                            item.item.generics(),
                        )?;
                        ResolvedPath::TypeNamespaceItem(ResolvedTypeNamespaceItem::Struct(
                            ResolvedStructItem {
                                item: item.item.clone(),
                                arguments: Some(new_args),
                            },
                        ))
                    }
                    ResolvedTypeNamespaceItem::Union(_) => {
                        bail!(unsupported(segment, "union generic arguments"));
                    }
                    ResolvedTypeNamespaceItem::ExternCrate(_)
                    | ResolvedTypeNamespaceItem::Module(_)
                    | ResolvedTypeNamespaceItem::OtherType(_)
                    | ResolvedTypeNamespaceItem::TypeParameter(_) => {
                        return Err(generics_not_allowed_err(
                            ctx.segment,
                            &resolved.description_for_error(),
                        ));
                    }
                    ResolvedTypeNamespaceItem::Trait(item) => {
                        ensure!(
                            item.arguments.is_none(),
                            "expected item with empty arguments"
                        );
                        let new_args = parse_generic_args(
                            context,
                            original_scope_path,
                            &ctx.segment.arguments,
                            &item.item.trait_path().clone().into(),
                            item.item.explicit_generics(),
                        )?;
                        ResolvedPath::TypeNamespaceItem(ResolvedTypeNamespaceItem::Trait(
                            ResolvedTraitItem {
                                item: item.item.clone(),
                                arguments: Some(new_args),
                            },
                        ))
                    }
                    ResolvedTypeNamespaceItem::TraitAlias(_) => {
                        bail!(unsupported(segment, "trait alias generic arguments"));
                    }
                    ResolvedTypeNamespaceItem::TypeAlias(_scope_path) => {
                        bail!(unsupported(segment, "type alias generic arguments"));
                    }
                },
                ResolvedPath::ValueNamespaceItem(_item) => {
                    bail!(unsupported(&ctx.segment.arguments, "generic arguments"));
                }
                ResolvedPath::MacroNamespaceItem(_) => {
                    bail!(unsupported(segment, "macro generic arguments"));
                }
            };
        }

        if ctx.is_last_segment {
            return Ok(resolved);
        } else {
            pos = match &resolved {
                ResolvedPath::TypeNamespaceItem(item) => match item {
                    ResolvedTypeNamespaceItem::ExternCrate(package_id) => {
                        ScopePath::new_package_root(package_id.clone())
                    }
                    ResolvedTypeNamespaceItem::Module(scope_path) => scope_path.clone(),
                    ResolvedTypeNamespaceItem::Enum(item) => item.item.enum_scope_path().clone(),
                    ResolvedTypeNamespaceItem::Struct(item) => {
                        item.item.struct_scope_path().clone()
                    }
                    ResolvedTypeNamespaceItem::Union(scope_path) => scope_path.clone(),
                    ResolvedTypeNamespaceItem::Trait(item) => item.item.trait_path().clone().into(),
                    ResolvedTypeNamespaceItem::TraitAlias(scope_path) => scope_path.clone(),
                    ResolvedTypeNamespaceItem::TypeAlias(scope_path) => scope_path.clone(),
                    ResolvedTypeNamespaceItem::TypeParameter(_) => {
                        bail!(unsupported(path, "descend into type parameter"));
                    }
                    ResolvedTypeNamespaceItem::OtherType(type_) => {
                        if let Some(scope) = type_.type_scope() {
                            scope
                        } else {
                            bail!("cannot descend into `{}`", type_);
                        }
                    }
                    ResolvedTypeNamespaceItem::EnumVariant(variant) => {
                        let next_segment = &path.segments[segment_index + 1];
                        bail!(Error::new(
                            ErrorId::UnresolvedNameInPath,
                            &next_segment.ident,
                            format!(
                                "cannot find `{}` in enum variant `{}`",
                                next_segment.ident, variant.item.path
                            ),
                            "cannot descend into enum variant",
                        ));
                    }
                },
                ResolvedPath::ValueNamespaceItem(_) | ResolvedPath::MacroNamespaceItem(_) => bail!(
                    "expected ResolvedPath::TypeNamespaceItem for all segments except the last one"
                ),
            };
            previous_resolved_item = Some(resolved);
        }
    }
    unreachable!()
}

fn parse_generic_args(
    context: &InterpreterContext,
    original_scope_path: &ScopePath,
    arguments: &syn::PathArguments,
    item_scope: &ScopePath,
    item_generics: &[GenericTypeParameter],
) -> anyhow::Result<Vec<Type>> {
    let arguments = match arguments {
        syn::PathArguments::None => bail!("unexpected empty generics"),
        syn::PathArguments::AngleBracketed(arguments) => arguments,
        syn::PathArguments::Parenthesized(_) => bail!("unexpected parenthesized generics"),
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
        ));
    }
    let mut new_types = Vec::new();
    for zipped in type_arguments.iter().zip_longest(item_generics) {
        let param_value = match zipped {
            EitherOrBoth::Both(arg, _) | EitherOrBoth::Left(arg) => {
                syn_type_to_type(context, original_scope_path, arg)?
            }
            EitherOrBoth::Right(param) => syn_type_to_type(
                context,
                item_scope,
                param
                    .default()
                    .context("expected param with default value")?,
            )?,
        };

        new_types.push(param_value);
    }
    Ok(new_types)
}
