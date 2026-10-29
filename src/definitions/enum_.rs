//! `enum` types.
use {
    crate::{
        Error, ErrorId, FastIndexMap, bail,
        definitions::{
            FieldsDefinitionKind, FunctionDefinition, Knowns, Parameter, Parameters, Repr,
            ReprItemKind, SubstitutionContext,
        },
        ensure,
        error::{Context, ErrorLevel, Result, WithErrSpan},
        execution::{MemoryRef, MemoryStore, execute_const_body},
        layout::MemoryLayout,
        packages::Definitions,
        scope_path::{EnumVariantPath, ScopePath},
        scoped,
        type_::{EnumType, FnType, IntegerType, IntegerValue, Type},
        type_check::{ConstAnalysisInput, ConstBody, SynConst},
    },
    cadd::ops::Cadd,
    derive_more::Deref,
    indexmap::IndexMap,
    serde::{Deserialize, Serialize},
    serde_rc::SerdeRc,
    std::{
        fmt::Display,
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct EnumItemInner {
    enum_scope_path: ScopePath,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    syn_item: Arc<syn::ItemEnum>,
    params: Vec<Parameter>,
    /// Discriminants, by variant name, as built by scope initialization.
    ///
    /// A discriminant is analysed like a const rooted in the enum's scope, and only the
    /// variants that declare one appear here.
    discriminants: FastIndexMap<Ident, SerdeRc<Arc<scoped::Expr>>>,
}

/// Type namespace item corresponding to an `enum`.
///
/// `EnumItem` is created and registered during scope initialization phase.
/// It can be used later at execution stage to obtain an `EnumDefinition`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumItem(#[serde(with = "serde_rc")] Arc<EnumItemInner>);

impl PartialEq for EnumItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for EnumItem {}
impl Hash for EnumItem {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl EnumItem {
    pub fn new(
        enum_scope_path: ScopePath,
        params: Vec<Parameter>,
        item: syn::ItemEnum,
        discriminants: impl IntoIterator<Item = (Ident, scoped::Expr)>,
    ) -> Self {
        Self(Arc::new(EnumItemInner {
            enum_scope_path,
            params,
            syn_item: Arc::new(item),
            discriminants: discriminants
                .into_iter()
                .map(|(ident, body)| (ident, SerdeRc(Arc::new(body))))
                .collect(),
        }))
    }

    /// The discriminant `variant` declares, if it declares one.
    pub fn discriminant(&self, variant: &Ident) -> Option<&Arc<scoped::Expr>> {
        self.0.discriminants.get(variant).map(|body| &body.0)
    }

    pub fn enum_scope_path(&self) -> &ScopePath {
        &self.0.enum_scope_path
    }

    pub fn syn_generics(&self) -> &syn::Generics {
        &self.0.syn_item.generics
    }

    pub fn params(&self) -> &[Parameter] {
        &self.0.params
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<EnumDefinition> {
        let path = &self.0.enum_scope_path;
        context
            .package_caches(path.package_id())?
            .enums
            .get_or_compute(
                path,
                || {
                    Error::new(
                        ErrorId::CyclicDefinition,
                        &self.0.syn_item.ident,
                        format!("cannot resolve enum `{path}` because it depends on itself"),
                        "cyclic definition",
                        error_level,
                    )
                },
                || EnumDefinition::parse(context, path, self, error_level),
            )
    }

    pub fn description_for_error(&self) -> String {
        format!("enum `{}`", self.0.syn_item.ident)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct EnumDefinitionInner {
    enum_scope_path: ScopePath,
    ident: Ident,
    tag_type: IntegerType,
    repr: Repr,
    params: Parameters,
    // Use `IndexMap` to preserve declaration order.
    variants: IndexMap<Ident, SerdeRc<Arc<EnumVariantDefinitionInfo>>>,
}

/// `enum` item with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumDefinition(#[serde(with = "serde_rc")] Arc<EnumDefinitionInner>);

impl PartialEq for EnumDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for EnumDefinition {}
impl Hash for EnumDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl EnumDefinition {
    pub fn parse(
        context: Definitions<'_>,
        enum_scope_path: &ScopePath,
        item: &EnumItem,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let repr = Repr::parse(&item.0.syn_item.attrs, ReprItemKind::Enum, error_level)?;
        // The type of the discriminant *expressions*, which `rustc` fixes at `isize` for a
        // reprless enum -- `enum E { A = 'a' as isize }` only type-checks because of it. The
        // tag actually stored is narrowed below, once the values are known.
        let discriminant_type = repr.integer.unwrap_or(IntegerType::ISize);
        // Enums don't inherit knowns from outer items.
        let bounds = context.scope_bounds(enum_scope_path, &Knowns::EMPTY, error_level)?;
        let params = Parameters::new(item.params().to_vec(), bounds);
        let knowns = params.bounds().clone().into_knowns();
        let mut variants = IndexMap::<_, SerdeRc<Arc<EnumVariantDefinitionInfo>>>::default();
        let mut previous_discriminant_value = None;
        for (index, variant_item) in item.0.syn_item.variants.iter().enumerate() {
            let fields = FieldsDefinitionKind::parse(
                context,
                enum_scope_path,
                &variant_item.fields,
                &knowns,
                error_level,
            )?;

            let definition = EnumVariantDefinitionInfo {
                index,
                ident: variant_item.ident.clone(),
                fields,
                discriminant: parse_discriminant_repr(
                    context,
                    enum_scope_path,
                    &knowns,
                    variant_item,
                    item.discriminant(&variant_item.ident),
                    discriminant_type,
                    previous_discriminant_value,
                    error_level,
                )?,
            };

            if variants
                .values()
                .any(|variant| variant.discriminant == definition.discriminant)
            {
                bail!(Error::new(
                    ErrorId::DiscriminantConflict,
                    variant_item,
                    format!(
                        "discriminant value `{}` assigned more than once",
                        definition.discriminant
                    ),
                    "discriminants must be unique",
                    ErrorLevel::Detailed
                ));
            }
            previous_discriminant_value = Some(definition.discriminant);
            variants.insert(variant_item.ident.clone(), SerdeRc(Arc::new(definition)));
        }

        let tag_type = match repr.integer {
            Some(type_) => type_,
            None => narrowest_tag_type(&variants)?,
        };

        Ok(Self(Arc::new(EnumDefinitionInner {
            enum_scope_path: enum_scope_path.clone(),
            ident: item.0.syn_item.ident.clone(),
            repr,
            tag_type,
            params,
            variants,
        })))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    /// The integer a variant's tag occupies in memory, which is as narrow as the
    /// discriminants allow -- not the `isize` their expressions were evaluated at.
    pub fn tag_type(&self) -> IntegerType {
        self.0.tag_type
    }

    pub fn repr_discriminant_type(&self) -> Option<IntegerType> {
        self.0.repr.integer
    }

    pub fn display(
        &self,
        layout: &MemoryLayout,
        memory: &MemoryRef,
        context: Definitions<'_>,
    ) -> Result<String> {
        if self.0.variants.is_empty() {
            bail!(
                ErrorLevel::Detailed,
                "enums with no variants have no valid value"
            );
        }
        let enum_memory_layout = layout
            .kind
            .as_enum()
            .context(ErrorLevel::Detailed, "enum memory layout kind mismatch")?;

        if let Some(discriminant_byte_range) = enum_memory_layout.discriminant_byte_range.clone() {
            let discriminant = memory.slice(discriminant_byte_range)?;
            let variant_memory_layout = enum_memory_layout
                .variants
                .iter()
                .find(|v| {
                    discriminant
                        .data_equals_slice(&v.discriminant)
                        .is_ok_and(|x| x)
                })
                .context(ErrorLevel::Detailed, "invalid discriminant value")?;
            // `memory`, not the payload slice: a variant's field offsets are relative to
            // the whole value and already step over the discriminant.
            let fields = variant_memory_layout.variant.fields().display(
                &variant_memory_layout.fields,
                memory,
                context,
            )?;
            Ok(format!(
                "{}{}",
                variant_memory_layout.variant.ident(),
                fields
            ))
        } else {
            ensure!(
                self.0.variants.len() == 1,
                ErrorLevel::Detailed,
                "assertion failed: self.0.variants.len() == 1"
            );
            let variant = &self.0.variants[0];
            let variant_memory_layout = enum_memory_layout
                .variants
                .first()
                .context(ErrorLevel::Detailed, "missing variant memory layout")?;
            let fields = variant
                .fields
                .display(&variant_memory_layout.fields, memory, context)?;
            Ok(format!("{}{}", variant.ident, fields))
        }
    }

    pub fn params(&self) -> &Parameters {
        &self.0.params
    }

    pub fn variants(&self) -> Vec<EnumVariantDefinition> {
        self.0
            .variants
            .values()
            .map(|v| EnumVariantDefinition {
                info: (**v).clone(),
                enum_: self.clone(),
            })
            .collect()
    }

    pub fn enum_scope_path(&self) -> &ScopePath {
        &self.0.enum_scope_path
    }

    pub fn variant(&self, ident: &Ident) -> Result<EnumVariantDefinition> {
        self.0
            .variants
            .get(ident)
            .context(ErrorLevel::Detailed, "variant not found in enum")
            .map(|v| EnumVariantDefinition {
                info: (**v).clone(),
                enum_: self.clone(),
            })
    }

    pub fn as_type(&self) -> EnumType {
        EnumType::new(
            self.0.enum_scope_path.clone(),
            self.0.params.values().to_vec(),
        )
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let params = self.0.params.substitute_params(context)?;
        let knowns = params.bounds().to_knowns_with(context.knowns);
        let context = context.with_knowns(&knowns);

        Ok(Self(Arc::new(EnumDefinitionInner {
            params,
            enum_scope_path: self.0.enum_scope_path.clone(),
            ident: self.0.ident.clone(),
            tag_type: self.0.tag_type,
            repr: self.0.repr,
            variants: self
                .0
                .variants
                .values()
                .map(|v| {
                    v.substitute_params(context)
                        .map(|v| (v.ident.clone(), SerdeRc(Arc::new(v))))
                })
                .collect::<Result<IndexMap<_, _>>>()?,
        })))
    }
}

impl Display for EnumDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "enum `{}`", self.ident())
    }
}

#[derive(derive_more::Debug, Serialize, Deserialize)]
struct EnumVariantItemInner {
    path: EnumVariantPath,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    item: Arc<syn::Variant>,
    enum_params: Vec<Parameter>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    enum_syn_generics: Arc<syn::Generics>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumVariantItem(#[serde(with = "serde_rc")] Arc<EnumVariantItemInner>);

impl PartialEq for EnumVariantItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl EnumVariantItem {
    pub fn new(
        path: EnumVariantPath,
        item: Arc<syn::Variant>,
        enum_params: Vec<Parameter>,
        enum_syn_generics: Arc<syn::Generics>,
    ) -> Self {
        Self(Arc::new(EnumVariantItemInner {
            path,
            item,
            enum_params,
            enum_syn_generics,
        }))
    }

    pub fn path(&self) -> &EnumVariantPath {
        &self.0.path
    }

    pub fn ident(&self) -> &Ident {
        &self.0.item.ident
    }

    pub fn enum_params(&self) -> &[Parameter] {
        &self.0.enum_params
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<EnumVariantDefinition> {
        let item = context
            .item_graph
            .enum_item(&self.0.path.enum_scope)?
            .clone();
        item.definition(context, error_level)?
            .variant(&self.0.path.variant)
    }
}

pub type EnumVariantDiscriminantValue = IntegerValue;

impl EnumVariantDiscriminantValue {
    pub fn zero(type_: IntegerType) -> Self {
        match type_ {
            IntegerType::I8 => Self::I8(0),
            IntegerType::I16 => Self::I16(0),
            IntegerType::I32 => Self::I32(0),
            IntegerType::I64 => Self::I64(0),
            IntegerType::I128 => Self::I128(0),
            IntegerType::U8 => Self::U8(0),
            IntegerType::U16 => Self::U16(0),
            IntegerType::U32 => Self::U32(0),
            IntegerType::U64 => Self::U64(0),
            IntegerType::U128 => Self::U128(0),
            IntegerType::ISize => Self::ISize(0),
            IntegerType::USize => Self::USize(0),
        }
    }

    pub fn next(self) -> Result<Self> {
        let value = match self {
            Self::I8(value) => Self::I8(
                value
                    .cadd(1)
                    .context(ErrorLevel::Detailed, "enum discriminant overflow")?,
            ),
            Self::I16(value) => Self::I16(
                value
                    .cadd(1)
                    .context(ErrorLevel::Detailed, "enum discriminant overflow")?,
            ),
            Self::I32(value) => Self::I32(
                value
                    .cadd(1)
                    .context(ErrorLevel::Detailed, "enum discriminant overflow")?,
            ),
            Self::I64(value) => Self::I64(
                value
                    .cadd(1)
                    .context(ErrorLevel::Detailed, "enum discriminant overflow")?,
            ),
            Self::I128(value) => Self::I128(
                value
                    .cadd(1)
                    .context(ErrorLevel::Detailed, "enum discriminant overflow")?,
            ),
            Self::U8(value) => Self::U8(
                value
                    .cadd(1)
                    .context(ErrorLevel::Detailed, "enum discriminant overflow")?,
            ),
            Self::U16(value) => Self::U16(
                value
                    .cadd(1)
                    .context(ErrorLevel::Detailed, "enum discriminant overflow")?,
            ),
            Self::U32(value) => Self::U32(
                value
                    .cadd(1)
                    .context(ErrorLevel::Detailed, "enum discriminant overflow")?,
            ),
            Self::U64(value) => Self::U64(
                value
                    .cadd(1)
                    .context(ErrorLevel::Detailed, "enum discriminant overflow")?,
            ),
            Self::U128(value) => Self::U128(
                value
                    .cadd(1)
                    .context(ErrorLevel::Detailed, "enum discriminant overflow")?,
            ),
            Self::ISize(value) => Self::ISize(
                value
                    .cadd(1)
                    .context(ErrorLevel::Detailed, "enum discriminant overflow")?,
            ),
            Self::USize(value) => Self::USize(
                value
                    .cadd(1)
                    .context(ErrorLevel::Detailed, "enum discriminant overflow")?,
            ),
        };
        Ok(value)
    }

    pub fn load_from_memory(source: &MemoryRef, type_: IntegerType) -> Result<Self> {
        let size = type_.byte_size();
        ensure!(
            size == source.len(),
            ErrorLevel::Detailed,
            "enum discriminant len mismatch"
        );
        let output = match type_ {
            IntegerType::I8 => Self::I8(source.load_value()?),
            IntegerType::I16 => Self::I16(source.load_value()?),
            IntegerType::I32 => Self::I32(source.load_value()?),
            IntegerType::I64 => Self::I64(source.load_value()?),
            IntegerType::I128 => Self::I128(source.load_value()?),
            IntegerType::U8 => Self::U8(source.load_value()?),
            IntegerType::U16 => Self::U16(source.load_value()?),
            IntegerType::U32 => Self::U32(source.load_value()?),
            IntegerType::U64 => Self::U64(source.load_value()?),
            IntegerType::U128 => Self::U128(source.load_value()?),
            IntegerType::ISize => Self::ISize(source.load_value()?),
            IntegerType::USize => Self::USize(source.load_value()?),
        };
        Ok(output)
    }

    pub fn to_bytes(self) -> Vec<u8> {
        match self {
            Self::I8(value) => value.to_ne_bytes().into(),
            Self::I16(value) => value.to_ne_bytes().into(),
            Self::I32(value) => value.to_ne_bytes().into(),
            Self::I64(value) => value.to_ne_bytes().into(),
            Self::I128(value) => value.to_ne_bytes().into(),
            Self::U8(value) => value.to_ne_bytes().into(),
            Self::U16(value) => value.to_ne_bytes().into(),
            Self::U32(value) => value.to_ne_bytes().into(),
            Self::U64(value) => value.to_ne_bytes().into(),
            Self::U128(value) => value.to_ne_bytes().into(),
            Self::ISize(value) => value.to_ne_bytes().into(),
            Self::USize(value) => value.to_ne_bytes().into(),
        }
    }

    /// The value as the bytes a tag of `type_` holds, which is narrower than the
    /// discriminant's own type whenever the tag was narrowed.
    ///
    /// `type_` was chosen to hold every discriminant, so nothing is ever lost here; a value
    /// that does not fit is a bug in whoever chose it, and says so rather than truncating.
    pub fn to_bytes_as(self, type_: IntegerType) -> Result<Vec<u8>> {
        if self.type_() == type_ {
            return Ok(self.to_bytes());
        }
        // Only a narrowed tag reaches here, and narrowing reads `isize` discriminants.
        let Self::ISize(value) = self else {
            bail!(
                ErrorLevel::Detailed,
                "cannot represent the {} discriminant `{self}` as a {type_} tag",
                self.type_()
            );
        };
        let does_not_fit = || {
            Error::new_spanless(
                ErrorId::Internal,
                format!("discriminant `{value}` does not fit a {type_} tag"),
                ErrorLevel::Detailed,
            )
        };
        match type_ {
            IntegerType::I8 => i8::try_from(value).map(|v| v.to_ne_bytes().to_vec()),
            IntegerType::I16 => i16::try_from(value).map(|v| v.to_ne_bytes().to_vec()),
            IntegerType::I32 => i32::try_from(value).map(|v| v.to_ne_bytes().to_vec()),
            IntegerType::I64 => i64::try_from(value).map(|v| v.to_ne_bytes().to_vec()),
            IntegerType::I128 => i128::try_from(value).map(|v| v.to_ne_bytes().to_vec()),
            IntegerType::U8 => u8::try_from(value).map(|v| v.to_ne_bytes().to_vec()),
            IntegerType::U16 => u16::try_from(value).map(|v| v.to_ne_bytes().to_vec()),
            IntegerType::U32 => u32::try_from(value).map(|v| v.to_ne_bytes().to_vec()),
            IntegerType::U64 => u64::try_from(value).map(|v| v.to_ne_bytes().to_vec()),
            IntegerType::U128 => u128::try_from(value).map(|v| v.to_ne_bytes().to_vec()),
            IntegerType::ISize => Ok(value.to_ne_bytes().to_vec()),
            IntegerType::USize => usize::try_from(value).map(|v| v.to_ne_bytes().to_vec()),
        }
        .map_err(|_| does_not_fit())
    }
}

impl MemoryStore for EnumVariantDiscriminantValue {
    fn store_to_memory(&self, destination: &MemoryRef) -> Result<()> {
        match self {
            EnumVariantDiscriminantValue::I8(value) => value.store_to_memory(destination),
            EnumVariantDiscriminantValue::I16(value) => value.store_to_memory(destination),
            EnumVariantDiscriminantValue::I32(value) => value.store_to_memory(destination),
            EnumVariantDiscriminantValue::I64(value) => value.store_to_memory(destination),
            EnumVariantDiscriminantValue::I128(value) => value.store_to_memory(destination),
            EnumVariantDiscriminantValue::U8(value) => value.store_to_memory(destination),
            EnumVariantDiscriminantValue::U16(value) => value.store_to_memory(destination),
            EnumVariantDiscriminantValue::U32(value) => value.store_to_memory(destination),
            EnumVariantDiscriminantValue::U64(value) => value.store_to_memory(destination),
            EnumVariantDiscriminantValue::U128(value) => value.store_to_memory(destination),
            EnumVariantDiscriminantValue::ISize(value) => value.store_to_memory(destination),
            EnumVariantDiscriminantValue::USize(value) => value.store_to_memory(destination),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct EnumVariantDefinitionInfo {
    index: usize,
    ident: Ident,
    discriminant: EnumVariantDiscriminantValue,
    fields: FieldsDefinitionKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumVariantDefinition {
    #[serde(with = "serde_rc")]
    info: Arc<EnumVariantDefinitionInfo>,
    enum_: EnumDefinition,
}

impl PartialEq for EnumVariantDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.info, &other.info) && self.enum_ == other.enum_
    }
}
impl Eq for EnumVariantDefinition {}
impl Hash for EnumVariantDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.info).hash(state);
        self.enum_.hash(state);
    }
}

impl EnumVariantDefinitionInfo {
    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            index: self.index,
            ident: self.ident.clone(),
            discriminant: self.discriminant,
            fields: self.fields.substitute_params(context)?,
        })
    }
}

impl EnumVariantDefinition {
    pub fn description_for_error(&self) -> String {
        let text = match &self.info.fields {
            FieldsDefinitionKind::Named { .. } => "struct variant",
            FieldsDefinitionKind::Unnamed(_) => "tuple variant",
            FieldsDefinitionKind::Unit => "unit variant",
        };
        format!("{} `{}::{}`", text, self.enum_scope_path(), self.info.ident)
    }

    pub fn enum_(&self) -> &EnumDefinition {
        &self.enum_
    }

    pub fn fields(&self) -> &FieldsDefinitionKind {
        &self.info.fields
    }

    pub fn path(&self) -> EnumVariantPath {
        EnumVariantPath {
            enum_scope: self.enum_scope_path().clone(),
            variant: self.ident().clone(),
        }
    }

    pub fn ident(&self) -> &Ident {
        &self.info.ident
    }

    pub fn discriminant(&self) -> EnumVariantDiscriminantValue {
        self.info.discriminant
    }

    pub fn enum_scope_path(&self) -> &ScopePath {
        self.enum_.enum_scope_path()
    }

    pub fn as_type(&self) -> EnumType {
        self.enum_.as_type()
    }

    pub fn as_function(&self) -> Option<FunctionDefinition> {
        let FieldsDefinitionKind::Unnamed(fields) = &self.info.fields else {
            return None;
        };
        let fn_type = FnType::new(
            fields.iter().map(|f| f.type_().clone()).collect(),
            Type::Enum(self.as_type()),
        );
        Some(FunctionDefinition::new_from_struct_or_variant(
            self.ident().clone(),
            self.enum_.params().clone(),
            false,
            self.clone().into(),
            fn_type,
            self.enum_scope_path().clone(),
        ))
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        let enum_ = self.enum_.substitute_params(context)?;
        enum_.variant(&self.info.ident)
    }

    pub fn construct_fn_like_value(
        &self,
        args: &[MemoryRef],
        output_memory: &MemoryRef,
        context: Definitions<'_>,
    ) -> Result<MemoryRef> {
        let FieldsDefinitionKind::Unnamed(fields) = &self.info.fields else {
            bail!(ErrorLevel::Detailed, "not a function-like variant");
        };
        ensure!(
            fields.len() == args.len(),
            ErrorLevel::Detailed,
            "field number mismatch"
        );
        let memory_layout = Type::Enum(self.as_type()).memory_layout(context)?;
        let enum_memory_layout = memory_layout
            .kind
            .as_enum()
            .context(ErrorLevel::Detailed, "enum memory layout kind mismatch")?;
        let byte_size = memory_layout
            .size
            .context(ErrorLevel::Detailed, "missing enum size in memory layout")?;
        ensure!(
            output_memory.len() == byte_size,
            ErrorLevel::Detailed,
            "output memory length mismatch"
        );
        let variant_memory_layout = enum_memory_layout
            .variants
            .get(self.info.index)
            .context(ErrorLevel::Detailed, "invalid enum variant index")?;
        if let Some(discriminant_byte_range) = enum_memory_layout.discriminant_byte_range.clone() {
            output_memory
                .slice(discriminant_byte_range)?
                .set_from_slice(&variant_memory_layout.discriminant)?;
        }
        ensure!(
            variant_memory_layout.fields.len() == args.len(),
            ErrorLevel::Detailed,
            "field number mismatch"
        );

        for (arg, layout) in args.iter().zip(&variant_memory_layout.fields) {
            let size = layout
                .layout
                .size
                .context(ErrorLevel::Detailed, "unsized field in enum")?;
            output_memory
                .slice(layout.offset..layout.offset + size)?
                .set_from(arg)?;
        }
        Ok(output_memory.clone())
    }

    pub fn index(&self) -> usize {
        self.info.index
    }
}

/// The narrowest integer that can hold every discriminant or an enum.
/// Signed if any discriminant is negative, unsigned otherwise.
///
/// Never `isize`/`usize`: a fixed width keeps a layout from depending on the host.
fn narrowest_tag_type(
    variants: &IndexMap<Ident, SerdeRc<Arc<EnumVariantDefinitionInfo>>>,
) -> Result<IntegerType> {
    let mut lowest = 0i128;
    let mut highest = 0i128;
    for variant in variants.values() {
        // Only a reprless enum is narrowed, and its discriminants were evaluated at `isize`.
        let EnumVariantDiscriminantValue::ISize(value) = variant.discriminant else {
            bail!(
                ErrorLevel::Detailed,
                "cannot narrow a tag over the {} discriminant `{}`",
                variant.discriminant.type_(),
                variant.discriminant
            );
        };
        lowest = lowest.min(value as i128);
        highest = highest.max(value as i128);
    }
    let candidates: &[(IntegerType, i128, i128)] = if lowest < 0 {
        &[
            (IntegerType::I8, i8::MIN as i128, i8::MAX as i128),
            (IntegerType::I16, i16::MIN as i128, i16::MAX as i128),
            (IntegerType::I32, i32::MIN as i128, i32::MAX as i128),
            (IntegerType::I64, i64::MIN as i128, i64::MAX as i128),
        ]
    } else {
        &[
            (IntegerType::U8, 0, u8::MAX as i128),
            (IntegerType::U16, 0, u16::MAX as i128),
            (IntegerType::U32, 0, u32::MAX as i128),
            (IntegerType::U64, 0, u64::MAX as i128),
        ]
    };
    candidates
        .iter()
        .find(|(_, low, high)| lowest >= *low && highest <= *high)
        .map(|(type_, ..)| *type_)
        .context(
            ErrorLevel::Detailed,
            "no integer type holds every discriminant",
        )
}

#[allow(clippy::too_many_arguments)]
fn parse_discriminant_repr(
    context: Definitions<'_>,
    enum_scope_path: &ScopePath,
    knowns: &Knowns,
    item: &syn::Variant,
    body: Option<&Arc<scoped::Expr>>,
    discriminant_type: IntegerType,
    previous: Option<EnumVariantDiscriminantValue>,
    error_level: ErrorLevel,
) -> Result<EnumVariantDiscriminantValue> {
    let Some(body) = body else {
        if let Some(previous) = previous {
            return previous.next();
        } else {
            return Ok(EnumVariantDiscriminantValue::zero(discriminant_type));
        }
    };

    // A discriminant is analyzed and evaluated like a const: its declared type is the
    // enum's discriminant type. Using generics in a discriminant is forbidden, so there
    // are no parameters to instantiate.
    let body = ConstBody::parse(
        context,
        &ConstAnalysisInput::new(
            SynConst::Discriminant(Arc::new(item.clone())),
            body.clone(),
            None,
            knowns.clone(),
            discriminant_type.into(),
            enum_scope_path.clone(),
        ),
    )?;
    // Const evaluation uses the interpreter's memory, the same one execution uses --
    // there is exactly one `Memory` per interpreter. A scratch buffer would work for a
    // discriminant, which only yields an integer, but const evaluation will run at more
    // stages once const generics are supported, and values produced by one stage have to
    // stay usable as memory references in the next.
    // TODO: deallocate
    let body = body.lower(context)?;
    let output_memory = context
        .memory
        .allocate_buffer(discriminant_type.byte_size(), 1)?;
    let value = execute_const_body(context, &body, &output_memory.as_ref(), error_level)
        .or_err_span(item.ident.span())?;
    let value = match discriminant_type {
        IntegerType::I8 => value.load_value::<i8>()?.into(),
        IntegerType::I16 => value.load_value::<i16>()?.into(),
        IntegerType::I32 => value.load_value::<i32>()?.into(),
        IntegerType::I64 => value.load_value::<i64>()?.into(),
        IntegerType::I128 => value.load_value::<i128>()?.into(),
        IntegerType::U8 => value.load_value::<u8>()?.into(),
        IntegerType::U16 => value.load_value::<u16>()?.into(),
        IntegerType::U32 => value.load_value::<u32>()?.into(),
        IntegerType::U64 => value.load_value::<u64>()?.into(),
        IntegerType::U128 => value.load_value::<u128>()?.into(),
        IntegerType::ISize => value.load_value::<isize>()?.into(),
        IntegerType::USize => value.load_value::<usize>()?.into(),
    };

    Ok(value)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Deref)]
pub struct EnumVariantValueItem(EnumVariantItem);

impl EnumVariantValueItem {
    pub fn new(item: EnumVariantItem) -> Self {
        Self(item)
    }

    pub fn path(&self) -> &EnumVariantPath {
        self.0.path()
    }

    pub fn definition(
        &self,
        context: Definitions<'_>,
        error_level: ErrorLevel,
    ) -> Result<EnumVariantDefinition> {
        self.0.definition(context, error_level)
    }
}
