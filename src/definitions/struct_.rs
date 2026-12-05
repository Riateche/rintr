//! `struct` types.

use {
    crate::{
        definitions::{
            FieldDefinition, FieldsDefinitionKind, FunctionDefinition, Knowns, Parameter,
            Parameters, Repr, ReprItemKind, SubstitutionContext,
        },
        error::{Error, ErrorId, ErrorLevel, Result},
        packages::Definitions,
        scope_path::ScopePath,
        type_::{FnType, LifetimeParameter, StructType, Type},
    },
    indexmap::IndexMap,
    serde::{Deserialize, Serialize},
    std::{
        fmt::{Debug, Display},
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct StructItemInner {
    struct_scope_path: ScopePath,
    params: Vec<Parameter>,
    lifetime_params: Vec<LifetimeParameter>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    item: Arc<syn::ItemStruct>,
}

/// Type namespace item corresponding to a `struct`.
///
/// `StructItem` is created and registered during scope initialization phase.
/// It can be used later at execution stage to obtain a `StructDefinition`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructItem(#[serde(with = "serde_rc")] Arc<StructItemInner>);

impl PartialEq for StructItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for StructItem {}
impl Hash for StructItem {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl StructItem {
    pub fn new(
        struct_scope_path: ScopePath,
        params: Vec<Parameter>,
        lifetime_params: Vec<LifetimeParameter>,
        item: Arc<syn::ItemStruct>,
    ) -> Self {
        Self(Arc::new(StructItemInner {
            struct_scope_path,
            params,
            lifetime_params,
            item,
        }))
    }

    pub fn struct_scope_path(&self) -> &ScopePath {
        &self.0.struct_scope_path
    }

    pub fn syn_generics(&self) -> &syn::Generics {
        &self.0.item.generics
    }

    pub fn params(&self) -> &[Parameter] {
        &self.0.params
    }

    /// The lifetime parameters the struct declares, in order.
    pub fn lifetime_params(&self) -> &[LifetimeParameter] {
        &self.0.lifetime_params
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<StructDefinition> {
        // `StructItem` and `StructValueItem` describe the same struct and key the same
        // cache entry, so a unit struct is parsed once whichever namespace reaches it first.
        let path = &self.0.struct_scope_path;
        context
            .package_caches(path.package_id())?
            .structs
            .get_or_compute(
                path,
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        &self.0.item.ident,
                        format!("cannot resolve struct `{path}` because it depends on itself"),
                        "cyclic definition",
                        error_level,
                    )
                },
                || {
                    StructDefinition::parse(
                        context,
                        path,
                        &self.0.item,
                        self.0.params.clone(),
                        error_level,
                    )
                },
            )
    }

    pub fn description_for_error(&self) -> String {
        format!("struct `{}`", self.0.item.ident)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StructDefinitionInner {
    // For closures - closure scope path.
    struct_scope_path: ScopePath,
    // `None` for an anonymous struct (closure or async function).
    kind: StructDefinitionKind,
    fields: FieldsDefinitionKind,
    params: Parameters,
    repr: Repr,
    /// The range of values the struct's single scalar field may hold, as specified in
    /// `#[rustc_layout_scalar_valid_range_start(N)]` and `_end(N)` attributes.
    /// Each end is `Some()` if specified, `None` if unlimited.
    scalar_valid_range: Option<(Option<u128>, Option<u128>)>,
}

const _: () = const {
    const fn assert_send<T: Send>() {}

    assert_send::<StructDefinition>();
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum StructDefinitionKind {
    Regular(Ident),
    Closure,
}

impl StructDefinitionKind {
    pub fn ident(&self) -> Option<&Ident> {
        match self {
            StructDefinitionKind::Regular(ident) => Some(ident),
            StructDefinitionKind::Closure => None,
        }
    }
}

/// `struct` item with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructDefinition(#[serde(with = "serde_rc")] Arc<StructDefinitionInner>);

impl Display for StructDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0.kind {
            StructDefinitionKind::Regular(ident) => write!(f, "struct {}", ident),
            StructDefinitionKind::Closure => write!(f, "<closure>"),
        }
    }
}

impl PartialEq for StructDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for StructDefinition {}
impl Hash for StructDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl StructDefinition {
    pub fn parse(
        context: Definitions<'_>,
        struct_scope_path: &ScopePath,
        item: &syn::ItemStruct,
        type_parameters: Vec<Parameter>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        // Structs don't inherit knowns from outer items.
        let bounds = context.scope_bounds(struct_scope_path, &Knowns::EMPTY, error_level)?;
        let knowns = bounds.to_knowns();
        let fields = FieldsDefinitionKind::parse(
            context,
            struct_scope_path,
            &item.fields,
            &knowns,
            error_level,
        )?;
        Ok(Self(Arc::new(StructDefinitionInner {
            struct_scope_path: struct_scope_path.clone(),
            kind: StructDefinitionKind::Regular(item.ident.clone()),
            fields,
            params: Parameters::new(type_parameters, bounds),
            repr: Repr::parse(&item.attrs, ReprItemKind::Struct, error_level)?,
            scalar_valid_range: parse_scalar_valid_range(&item.attrs, error_level)?,
        })))
    }

    /// Desugared representation of a closure.
    ///
    /// `params` are the parameters of the outer item that are carried over to this struct.
    /// A capture, an argument or the return type can name any of
    /// them, and so can the body. For a closure in a non-generic item they are empty.
    pub fn new_closure(
        closure_scope_path: ScopePath,
        fields: IndexMap<Ident, FieldDefinition>,
        params: Parameters,
    ) -> Self {
        Self(Arc::new(StructDefinitionInner {
            struct_scope_path: closure_scope_path,
            kind: StructDefinitionKind::Closure,
            fields: FieldsDefinitionKind::Named(fields),
            params,
            // A closure has no syntax to carry an attribute on.
            repr: Repr::default(),
            scalar_valid_range: None,
        }))
    }

    pub fn fields(&self) -> &FieldsDefinitionKind {
        &self.0.fields
    }

    pub fn repr(&self) -> Repr {
        self.0.repr
    }

    pub fn scalar_valid_range(&self) -> Option<(Option<u128>, Option<u128>)> {
        self.0.scalar_valid_range
    }

    pub fn kind(&self) -> &StructDefinitionKind {
        &self.0.kind
    }

    pub fn ident(&self) -> Option<&Ident> {
        self.0.kind.ident()
    }

    pub fn params(&self) -> &Parameters {
        &self.0.params
    }

    pub fn as_type(&self) -> StructType {
        StructType::new(
            self.0.struct_scope_path.clone(),
            self.0.params.values().to_vec(),
        )
    }

    pub fn is_value(&self) -> bool {
        matches!(
            self.fields(),
            FieldsDefinitionKind::Unit | FieldsDefinitionKind::Unnamed(_)
        )
    }

    pub fn as_function(&self) -> Option<FunctionDefinition> {
        let FieldsDefinitionKind::Unnamed(fields) = &self.0.fields else {
            return None;
        };
        let fn_type = FnType::new(
            fields.iter().map(|f| f.type_().clone()).collect(),
            Type::Struct(StructType::new(
                self.struct_scope_path().clone(),
                self.0.params.values().to_vec(),
            )),
        );
        let params = self.0.params.clone();
        Some(FunctionDefinition::new_from_struct_or_variant(
            // Unnamed structs don't have automatic constructor functions.
            self.ident()?.clone(),
            params.clone(),
            false,
            self.clone().into(),
            fn_type,
            self.0.struct_scope_path.clone(),
        ))
    }

    pub fn struct_scope_path(&self) -> &ScopePath {
        &self.0.struct_scope_path
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let params = self.0.params.substitute_params(context)?;
        let knowns = params.bounds().to_knowns().with(context.knowns.clone());
        let context = context.with_knowns(&knowns);

        Ok(Self(Arc::new(StructDefinitionInner {
            params,
            struct_scope_path: self.0.struct_scope_path.clone(),
            kind: self.0.kind.clone(),
            fields: self.0.fields.substitute_params(context)?,
            repr: self.0.repr,
            scalar_valid_range: self.0.scalar_valid_range,
        })))
    }

    pub fn description_for_error(&self) -> String {
        match &self.0.kind {
            StructDefinitionKind::Regular(_) => self.as_type().description_for_error(),
            StructDefinitionKind::Closure => {
                format!("closure `{}`", self.0.struct_scope_path)
            }
        }
    }
}

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct StructValueItemInner {
    struct_scope_path: ScopePath,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    item: Arc<syn::ItemStruct>,
    params: Vec<Parameter>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructValueItem(#[serde(with = "serde_rc")] Arc<StructValueItemInner>);

impl PartialEq for StructValueItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl StructValueItem {
    pub fn new(
        struct_scope_path: ScopePath,
        item: Arc<syn::ItemStruct>,
        generics: Vec<Parameter>,
    ) -> Self {
        Self(Arc::new(StructValueItemInner {
            struct_scope_path,
            item,
            params: generics,
        }))
    }

    pub fn item(&self) -> &syn::ItemStruct {
        &self.0.item
    }

    pub fn struct_scope_path(&self) -> &ScopePath {
        &self.0.struct_scope_path
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<StructDefinition> {
        // `StructItem` and `StructValueItem` describe the same struct and key the same
        // cache entry, so a unit struct is parsed once whichever namespace reaches it first.
        let path = &self.0.struct_scope_path;
        context
            .package_caches(path.package_id())?
            .structs
            .get_or_compute(
                path,
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        &self.0.item.ident,
                        format!("cannot resolve struct `{path}` because it depends on itself"),
                        "cyclic definition",
                        error_level,
                    )
                },
                || {
                    StructDefinition::parse(
                        context,
                        path,
                        &self.0.item,
                        self.0.params.clone(),
                        error_level,
                    )
                },
            )
    }
}

/// The `#[rustc_layout_scalar_valid_range_start/end(N)]` attributes among `attrs`.
fn parse_scalar_valid_range(
    attrs: &[syn::Attribute],
    error_level: ErrorLevel,
) -> Result<Option<(Option<u128>, Option<u128>)>> {
    let mut start = None;
    let mut end = None;
    for attr in attrs {
        let bound = if attr
            .path()
            .is_ident("rustc_layout_scalar_valid_range_start")
        {
            &mut start
        } else if attr.path().is_ident("rustc_layout_scalar_valid_range_end") {
            &mut end
        } else {
            continue;
        };
        let value = attr
            .parse_args::<syn::LitInt>()
            .and_then(|literal| literal.base10_parse::<u128>())
            .map_err(|error| {
                Error::new(
                    ErrorId::InvalidLiteral,
                    attr,
                    format!("invalid valid range: {error}"),
                    "expected an integer",
                    error_level,
                )
            })?;
        *bound = Some(value);
    }
    Ok((start.is_some() || end.is_some()).then_some((start, end)))
}
