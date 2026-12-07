use {
    crate::{
        bail,
        definitions::{
            ConstParameter, EnumVariantDefinition, FunctionDefinition, ImplItemDefinition, Knowns,
            ParameterValue, TraitInstance, WrittenGenerics,
        },
        error::{ErrorLevel, Result, WithErrSpan},
        infer::values_have_regions,
        namespace::{
            MacroNamespaceItem, NamespaceKind, TypeNamespaceItemKind, ValueNamespaceItemKind,
        },
        packages::ResolverEnv,
        path_resolver::{
            errors::cannot_descend_into,
            generics::{scope_to_trait, scope_to_type, type_alias_to_type},
        },
        scope_path::ScopePath,
        type_::{Type, TypeParseContext},
    },
    proc_macro2::Span,
    syn::spanned::Spanned,
};

/// Place where the path is being used.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathContext {
    /// Item declarations, expressions, etc.
    Regular,
    /// Import statements.
    Import,
    /// `pub(in ...)` specifier.
    VisibilitySpecifier,
}

#[derive(Debug, Clone, Copy)]
pub enum LookupType {
    // Looking for items explicitly defined in the scope
    // or explicitly imported into the scope by name.
    Explicit,
    // Looking for items brought into scope by glob (`*`) imports.
    GlobImports,
    // Looking for item provided by the standard library prelude and
    // the language prelude.
    Preludes,
}

/// Stage of path resolution. Every path resolution has two stages.
///
/// First, the normal stage runs, using the common resolution rules.
/// If it fails, lang prelude fallback stage runs. It tries to resolve
/// the path to an item in the [language prelude][1], ignoring other items that
/// may be shadowing it. For example, this works:
/// ```
/// mod f64 {
///     pub const X: u32 = 1;
/// }
///
/// fn main() {
///     println!("{}", f64::X); // 1
///     println!("{}", f64::MIN); // -17976931348623157000...000
///     let _y: f64 = 1.0;
/// }
/// ```
/// Even though `f64` module is clearly in scope and is shadowing `f64` primitive type in
/// the type namespace, the second path still resolves to associated constant `MIN`
/// of the primitive type, and `f64` resolves to the primitive type itself.
///
/// [1]: https://doc.rust-lang.org/reference/names/preludes.html#language-prelude
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ResolveStage {
    Normal,
    LangPreludeFallback,
}

#[derive(Debug)]
pub struct ResolvePathArgs<'a> {
    pub context: ResolverEnv<'a>,
    pub original_scope_path: &'a ScopePath,
    pub qself: Option<&'a syn::QSelf>,
    pub path: &'a syn::Path,
    pub namespace: NamespaceKind,
    pub path_context: PathContext,
    pub knowns: &'a Knowns,
    /// What is only so for the path that is being resolved.
    pub parse: TypeParseContext<'a>,
    pub error_level: ErrorLevel,
    /// Set by the resolver: the lifetimes the path writes, if it names a function.
    pub written: WrittenGenerics,
}

/// Output of `resolve_path`.
///
/// In general, one of `TypeNamespaceItem`, `ValueNamespaceItem`, or `MacroNamespaceItem`
/// is returned if possible. These 3 variants are also the only ones allowed for `Import`
/// and `VisibilitySpecifier` contexts.
///
/// Other variants are used when the referenced entity is not a namespace item at all (e.g. `Self`)
/// or if the path contains type parameter values.
#[derive(Debug, Clone, PartialEq)]
#[allow(
    clippy::enum_variant_names,
    reason = "just Type as variant name would be confusing because it's not just types"
)]
pub enum ResolvedPath {
    /// Path resolves to an item that participates in the type namespace
    /// (e.g. extern crate, module, enum, enum variant, struct, union, primitive type, trait).
    ///
    /// This variant can only be returned if `namespace: NamespaceKind::Type` was specified
    /// in the query.
    TypeNamespaceItem(TypeNamespaceItemKind),
    /// Path resolves to an item that participates in the value namespace
    /// (e.g. function, unit or function-like struct, unit or function-like enum variant,
    /// const or static item).
    ///
    /// This variant can only be returned if `namespace: NamespaceKind::Value` was specified
    /// in the query.
    ValueNamespaceItem(ValueNamespaceItemKind),
    /// Path resolves to a macro.
    ///
    /// This variant can only be returned if `namespace: NamespaceKind::Macro` was specified
    /// in the query.
    MacroNamespaceItem(MacroNamespaceItem),
    /// Path resolves to a type.
    ///
    /// This variant can only be returned for queries in `Type` or `Value` namespace.
    ///
    /// This variant is returned instead of `TypeNamespaceItem` if the path refers to one of the following:
    /// * A type parameter (which is not a type namespace item).
    /// * A primitive type from language prelude (which has no canonical type namespace item).
    /// * `Self` type (which can be any type at all,
    ///   and some of them cannot be represented as type namespace items).
    /// * Enum, enum variant, or struct with type parameter values specified (type namespace items do not carry
    ///   type parameter values).
    ///
    /// This variant is returned instead of `ValueNamespaceItem` if the path refers to `Self` type
    /// and that type is a unit or function-like struct.
    Type(Type),
    /// Path resolves to a trait.
    ///
    /// This variant can only be returned if `namespace: NamespaceKind::Type` was specified
    /// in the query.
    ///
    /// This variant is returned instead of `TypeNamespaceItem` if type parameter values
    /// are specified in the path.
    Trait(TraitInstance),
    /// Path resolves to a trait.
    ///
    /// This variant can only be returned for queries in `Type` or `Value` namespace.
    ///
    /// This variant is returned instead of `TypeNamespaceItem` or `ValueNamespaceItem`
    /// if type parameter values are specified in the path (either on the enum or on the variant).
    EnumVariant(EnumVariantDefinition),
    /// Path resolves to an item provided by an inherent `impl` or a trait impl.
    ///
    /// This variant can only be returned for queries in `Type` or `Value` namespace.
    /// The kind of returned item will always correspond to the requested namespace.
    ///
    /// It can only be returned if `path_context: PathContext::Regular` is specified.
    ImplItem(ImplItemDefinition),
    /// Path resolves to a function.
    ///
    /// This variant can only be returned if `namespace: NamespaceKind::Value` was specified
    /// in the query.
    ///
    /// This variant is returned instead of `ValueNamespaceItem` if type parameter values
    /// are specified in the path.
    Function(FunctionDefinition),
    /// Path resolves to a const parameter.
    ///
    /// This variant can only be returned if `namespace: NamespaceKind::Value` was specified
    /// in the query.
    ConstParameter(ConstParameter),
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
            ResolvedPath::ImplItem(item) => item.description_for_error(),
            ResolvedPath::Function(item) => format!("function `{}`", item.ident()),
            ResolvedPath::ConstParameter(item) => item.description_for_error(),
        }
    }

    /// Convert `ResolvedPath` to `ResolutionPos` if possible.
    ///
    /// This function should never be called for the last segment.
    pub fn pos(&self, ctx: &mut SegmentContext<'_>) -> Result<ResolutionPos> {
        let pos = match self {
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
                TypeNamespaceItemKind::Union(item) => {
                    ResolutionPos::Scope(item.union_scope_path().clone())
                }
                TypeNamespaceItemKind::Trait(item) => {
                    ResolutionPos::Scope(item.trait_path().clone().into())
                }
                TypeNamespaceItemKind::TraitAlias(item) => {
                    // A trait alias has no items of its own, and items of the target trait
                    // are unavailable, as a trait alias may refers to
                    // multiple traits. There is nothing a further segment could name.
                    bail!(cannot_descend_into(ctx, &item.description_for_error()));
                }
                TypeNamespaceItemKind::TypeAlias(item) => {
                    let type_ = type_alias_to_type(
                        ctx.interpreter
                            .require_definitions(ctx.path, ctx.error_level)?,
                        item,
                        true,
                        ctx.knowns,
                        // The alias is a step on the way, not a type that is written here.
                        &mut ctx.parse.without_elision(),
                        ctx.error_level,
                    )
                    .or_err_span(&ctx.segment.span())?;
                    ResolutionPos::Type(type_)
                }
                TypeNamespaceItemKind::EnumVariant(variant) => {
                    bail!(cannot_descend_into(
                        ctx,
                        &format!("enum variant `{}`", variant.path())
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
                bail!(cannot_descend_into(
                    ctx,
                    &format!("enum variant `{}`", variant.path())
                ));
            }
            ResolvedPath::ImplItem(item) => match item {
                ImplItemDefinition::Method(_) | ImplItemDefinition::Const(_) => bail!(
                    ErrorLevel::Detailed,
                    "expected ResolvedPath::TypeNamespaceItem for all segments except the last one",
                ),
                ImplItemDefinition::Type(definition) => {
                    ResolutionPos::Type(definition.type_or_unresolved())
                }
            },
            ResolvedPath::ValueNamespaceItem(_)
            | ResolvedPath::MacroNamespaceItem(_)
            | ResolvedPath::Function(_)
            | ResolvedPath::ConstParameter(_) => bail!(
                ErrorLevel::Detailed,
                "expected ResolvedPath::TypeNamespaceItem for all segments except the last one"
            ),
            ResolvedPath::Type(type_) => ResolutionPos::Type(type_.clone()),
            ResolvedPath::Trait(trait_) => ResolutionPos::Trait(trait_.clone()),
        };
        Ok(pos)
    }
}

/// Per-segment context.
#[derive(Debug)]
pub struct SegmentContext<'a> {
    pub interpreter: ResolverEnv<'a>,
    pub path_context: PathContext,
    /// Bounds in effect where the path is written.
    pub knowns: &'a Knowns,
    /// What is only so for the path that is being resolved.
    pub parse: TypeParseContext<'a>,
    pub error_level: ErrorLevel,
    /// Scope that contains the original path (for visibility resolution
    /// and determining imported traits).
    pub original_scope_path: &'a ScopePath,
    /// `Self` type specifier of the qualified path.
    pub qself: Option<&'a syn::QSelf>,
    /// `Self` type specified for the qualified path.
    pub qself_type: Option<&'a Type>,
    /// The whole path being resolved (used for error reporting).
    pub path: &'a syn::Path,

    pub stage: ResolveStage,
    /// What kind of item is expected for the current segment.
    pub segment_namespace: NamespaceKind,
    /// The current segment.
    pub segment: &'a syn::PathSegment,
    pub is_first_segment: bool,
    pub is_last_segment: bool,
    /// The previous segment is a leading `Self`, as in `Self::Item`.
    pub previous_segment_is_self_type: bool,

    pub next_segment: Option<&'a syn::PathSegment>,
    /// Set as the generic arguments of the segment are read: the ones written for a
    /// function, if any is written with a lifetime.
    pub written_arguments: Option<Vec<ParameterValue>>,
}

impl<'a> SegmentContext<'a> {
    /// Keep the generic arguments that the segment writes for a function, if they are of
    /// use: see [`WrittenGenerics`].
    pub fn note_written_arguments(&mut self, arguments: &[ParameterValue]) {
        if values_have_regions(arguments) {
            self.written_arguments = Some(arguments.to_vec());
        }
    }

    pub fn qself_span(&self) -> Span {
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

/// Intermediate position during path resolution.
///
/// Each time a path segment is processed, the current position is modified,
/// and the next segment is looked up in the next position. For example, for
/// a path `crate::a::B`, `ResolutionPos` consequently changes to `crate`,
/// `crate::a`, and finally `crate::a::B`.
///
/// `ResolutionPos` typically holds a `ScopePath`. However, it can become a `Type` or
/// `TraitInstance` if `ScopePath` cannot sufficiently describe the position data.
/// For example, in a path `S::<u32>::m`, after the first segment is processed,
/// the resolution pos becomes the `S<u32>` type (or trait).
#[derive(Debug, Clone)]
pub enum ResolutionPos {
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

    pub fn scope_path(&self) -> Option<&ScopePath> {
        match self {
            ResolutionPos::Scope(scope_path) => Some(scope_path),
            // For enum variant resolution.
            ResolutionPos::Type(Type::Enum(type_)) => Some(type_.enum_scope_path()),
            _ => None,
        }
    }

    pub fn type_(&self, ctx: &mut SegmentContext<'_>) -> Result<Option<Type>> {
        match self {
            ResolutionPos::Scope(scope_path) => scope_to_type(
                ctx.interpreter
                    .require_definitions(ctx.path, ctx.error_level)?,
                scope_path,
                ctx.knowns,
                ctx.parse.unknown_factory.as_deref_mut(),
                ctx.error_level,
            )
            .with_err_span(ctx.segment),
            ResolutionPos::Type(type_) => Ok(Some(type_.clone())),
            ResolutionPos::Trait(_) => Ok(None),
        }
    }

    pub fn trait_(&self, ctx: &mut SegmentContext<'_>) -> Result<Option<TraitInstance>> {
        match self {
            ResolutionPos::Scope(scope_path) => scope_to_trait(ctx, scope_path),
            ResolutionPos::Trait(trait_) => Ok(Some(trait_.clone())),
            ResolutionPos::Type(_) => Ok(None),
        }
    }

    pub fn scope(&self) -> Option<&ScopePath> {
        if let Self::Scope(v) = self {
            Some(v)
        } else {
            None
        }
    }
}
