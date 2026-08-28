//! `enum` types.
use {
    crate::{
        Error, ErrorId,
        analysis::{ConstAnalysisInput, ConstBody, SynConst},
        bail,
        context::InterpreterContext,
        definitions::{
            FieldsDefinitionKind, FunctionDefinition, TypeParameter, TypeParameters, bounds::Bounds,
        },
        ensure,
        error::{Context, ErrorLevel, Result},
        execution::{MemoryRef, MemoryStore, execute_const_body2},
        scope_path::{EnumVariantPath, ScopePath},
        type_::{EnumType, FnType, IntegerType, Type},
        value::EnumValue,
    },
    cadd::ops::Cadd,
    derive_more::{Deref, From},
    indexmap::IndexMap,
    parking_lot::Mutex,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    serde_rc::SerdeRc,
    std::{
        fmt::Display,
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(Debug, Serialize, Deserialize)]
struct EnumItemInner {
    enum_scope_path: ScopePath,
    syn_item: syn::ItemEnum,
    type_params: Vec<TypeParameter>,
    #[serde(with = "serde_rc")]
    definition: Arc<Mutex<Option<EnumDefinition>>>,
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
        generics: Vec<TypeParameter>,
        item: syn::ItemEnum,
    ) -> Self {
        Self(Arc::new(EnumItemInner {
            enum_scope_path,
            type_params: generics,
            syn_item: item,
            definition: Arc::new(Mutex::new(None)),
        }))
    }

    pub fn enum_scope_path(&self) -> &ScopePath {
        &self.0.enum_scope_path
    }

    pub fn type_params(&self) -> &[TypeParameter] {
        &self.0.type_params
    }

    pub fn definition(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> Result<EnumDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition =
            EnumDefinition::parse(context, &self.0.enum_scope_path, self, error_level)?;
        *lock = Some(definition.clone());
        Ok(definition)
    }

    pub fn description_for_error(&self) -> String {
        format!("enum `{}`", self.0.syn_item.ident)
    }
}

fn parse_repr(attrs: &[syn::Attribute]) -> Result<Option<IntegerType>> {
    let mut repr_type = None;
    for attr in attrs {
        if attr.path().is_ident("repr") {
            attr.parse_nested_meta(|meta| {
                let mut new_repr_type = None;
                if meta.path.is_ident("i8") {
                    new_repr_type = Some(IntegerType::I8);
                } else if meta.path.is_ident("i16") {
                    new_repr_type = Some(IntegerType::I16);
                } else if meta.path.is_ident("i32") {
                    new_repr_type = Some(IntegerType::I32);
                } else if meta.path.is_ident("i64") {
                    new_repr_type = Some(IntegerType::I64);
                } else if meta.path.is_ident("i128") {
                    new_repr_type = Some(IntegerType::I128);
                } else if meta.path.is_ident("u8") {
                    new_repr_type = Some(IntegerType::U8);
                } else if meta.path.is_ident("u16") {
                    new_repr_type = Some(IntegerType::U16);
                } else if meta.path.is_ident("u32") {
                    new_repr_type = Some(IntegerType::U32);
                } else if meta.path.is_ident("u64") {
                    new_repr_type = Some(IntegerType::U64);
                } else if meta.path.is_ident("u128") {
                    new_repr_type = Some(IntegerType::U128);
                } else if meta.path.is_ident("isize") {
                    new_repr_type = Some(IntegerType::ISize);
                } else if meta.path.is_ident("usize") {
                    new_repr_type = Some(IntegerType::USize);
                }

                if let Some(new_repr_type) = new_repr_type {
                    if repr_type.is_some() {
                        return Err(meta.error("conflicting representation hints"));
                    }
                    repr_type = Some(new_repr_type);
                }

                Ok(())
            })
            .context(ErrorLevel::Detailed, "invalid `repr` attribute")?;
        }
    }
    Ok(repr_type)
}

#[derive(Debug, Serialize, Deserialize)]
struct EnumDefinitionInner {
    enum_scope_path: ScopePath,
    ident: Ident,
    discriminant_type: IntegerType,
    repr_discriminant_type: Option<IntegerType>,
    type_params: TypeParameters,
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
        context: &InterpreterContext,
        enum_scope_path: &ScopePath,
        item: &EnumItem,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let repr_discriminant_type = parse_repr(&item.0.syn_item.attrs)?;
        let discriminant_type = repr_discriminant_type.unwrap_or(IntegerType::ISize);
        let bounds = Bounds::parse(
            context,
            enum_scope_path,
            &item.0.syn_item.generics,
            error_level,
        )?;
        context
            .scopes
            .get(enum_scope_path)?
            .set_bounds(bounds.clone());
        let type_params = TypeParameters::new(item.type_params().to_vec(), bounds);
        let mut variants = IndexMap::<_, SerdeRc<Arc<EnumVariantDefinitionInfo>>>::default();
        let mut previous_discriminant_value = None;
        for variant_item in &item.0.syn_item.variants {
            let definition = EnumVariantDefinitionInfo::parse(
                context,
                enum_scope_path,
                variant_item,
                discriminant_type,
                previous_discriminant_value,
                error_level,
            )?;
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

        Ok(Self(Arc::new(EnumDefinitionInner {
            enum_scope_path: enum_scope_path.clone(),
            ident: item.0.syn_item.ident.clone(),
            repr_discriminant_type,
            discriminant_type,
            type_params,
            variants,
        })))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn discriminant_type(&self) -> IntegerType {
        self.0.discriminant_type
    }

    pub fn has_discriminant_bytes(&self) -> bool {
        self.0.repr_discriminant_type.is_some() || self.0.variants.len() > 1
    }

    pub fn byte_size(&self, context: &InterpreterContext, span: &Span) -> Result<Option<usize>> {
        if self.0.variants.is_empty() {
            return Ok(Some(0));
        }
        let mut variant_sizes = Vec::new();
        for variant in self.0.variants.values() {
            let Some(size) = variant.fields.try_byte_size(context, span)? else {
                return Ok(None);
            };
            variant_sizes.push(size);
        }
        let max_variant_size = *variant_sizes.iter().max().expect("verified len above");
        let size = if self.has_discriminant_bytes() {
            max_variant_size + self.0.discriminant_type.byte_size()
        } else {
            max_variant_size
        };
        Ok(Some(size))
    }

    pub fn value_from_bytes(
        &self,
        context: &InterpreterContext,
        span: &Span,
        bytes: &[u8],
    ) -> Result<EnumValue> {
        if self.0.variants.is_empty() {
            bail!(
                ErrorLevel::Detailed,
                "enums with no variants have no valid value"
            );
        }
        if !self.has_discriminant_bytes() {
            ensure!(
                self.0.variants.len() == 1,
                ErrorLevel::Detailed,
                "assertion failed: self.0.variants.len() == 1"
            );
            let variant = &self.0.variants[0];
            let fields = variant.fields.value_from_bytes(context, span, bytes)?;
            let variant = EnumVariantDefinition {
                info: (**variant).clone(),
                enum_: self.clone(),
            };
            let value = EnumValue::new_validated(variant, fields);
            return Ok(value);
        }

        let discriminant_bytes = self.0.discriminant_type.byte_size();
        let discriminant =
            EnumVariantDiscriminantValue::from_bytes(self.0.discriminant_type, bytes)?;
        let variant = self
            .0
            .variants
            .values()
            .find(|v| v.0.discriminant == discriminant)
            .context(ErrorLevel::Detailed, "invalid discriminant value")?;
        let payload_byte_size = variant
            .fields
            .try_byte_size(context, span)?
            .context(ErrorLevel::Detailed, "unsized type")?;

        let payload_bytes = bytes
            .get(discriminant_bytes..discriminant_bytes + payload_byte_size)
            .context(ErrorLevel::Detailed, "not enough bytes")?;

        let fields = variant
            .fields
            .value_from_bytes(context, span, payload_bytes)?;
        let variant = EnumVariantDefinition {
            info: (**variant).clone(),
            enum_: self.clone(),
        };
        let value = EnumValue::new_validated(variant, fields);

        let total_byte_size = self
            .byte_size(context, span)?
            .context(ErrorLevel::Detailed, "unsized type")?;
        ensure!(
            bytes.len() == total_byte_size,
            ErrorLevel::Detailed,
            "too many bytes"
        );

        Ok(value)
    }

    pub fn display(
        &self,
        memory: &MemoryRef,
        context: &InterpreterContext,
        span: &Span,
    ) -> Result<String> {
        if self.0.variants.is_empty() {
            bail!(
                ErrorLevel::Detailed,
                "enums with no variants have no valid value"
            );
        }
        if !self.has_discriminant_bytes() {
            ensure!(
                self.0.variants.len() == 1,
                ErrorLevel::Detailed,
                "assertion failed: self.0.variants.len() == 1"
            );
            let variant = &self.0.variants[0];
            let fields = variant.fields.display(memory, context, span)?;
            return Ok(format!("{}{}", variant.ident, fields));
        }

        let discriminant_bytes = self.0.discriminant_type.byte_size();
        let discriminant = EnumVariantDiscriminantValue::load_from_memory(
            &memory.slice(0..discriminant_bytes)?,
            self.0.discriminant_type,
        )?;
        let variant = self
            .0
            .variants
            .values()
            .find(|v| v.0.discriminant == discriminant)
            .context(ErrorLevel::Detailed, "invalid discriminant value")?;
        let payload_bytes = memory.slice(discriminant_bytes..)?;
        let fields = variant.fields.display(&payload_bytes, context, span)?;
        Ok(format!("{}{}", variant.ident, fields))
    }

    pub fn type_params(&self) -> &TypeParameters {
        &self.0.type_params
    }

    // #[expect(dead_code)]
    // pub fn variants(&self) -> &IndexMap<Ident, EnumVariantDefinition> {
    //     &self.0.variants
    // }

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
            self.0.type_params.values().to_vec(),
        )
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self(Arc::new(EnumDefinitionInner {
            type_params: self.0.type_params.substitute_params(
                context,
                span,
                mapping,
                None,
                error_level,
            )?,
            enum_scope_path: self.0.enum_scope_path.clone(),
            ident: self.0.ident.clone(),
            discriminant_type: self.0.discriminant_type,
            repr_discriminant_type: self.0.repr_discriminant_type,
            variants: self
                .0
                .variants
                .values()
                .map(|v| {
                    v.substitute_params(context, span, mapping, error_level)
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

#[derive(Debug, Serialize, Deserialize)]
struct EnumVariantItemInner {
    path: EnumVariantPath,
    #[serde(with = "serde_rc")]
    item: Arc<syn::Variant>,
    enum_generics: Vec<TypeParameter>,
    #[serde(with = "serde_rc")]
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
        enum_generics: Vec<TypeParameter>,
        enum_syn_generics: Arc<syn::Generics>,
    ) -> Self {
        Self(Arc::new(EnumVariantItemInner {
            path,
            item,
            enum_generics,
            enum_syn_generics,
        }))
    }

    pub fn path(&self) -> &EnumVariantPath {
        &self.0.path
    }

    pub fn ident(&self) -> &Ident {
        &self.0.item.ident
    }

    pub fn enum_generics(&self) -> &[TypeParameter] {
        &self.0.enum_generics
    }

    pub fn definition(
        &self,
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> Result<EnumVariantDefinition> {
        let item = context.scopes.enum_item(&self.0.path.enum_scope)?.clone();
        item.definition(context, error_level)?
            .variant(&self.0.path.variant)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, From, Serialize, Deserialize)]
pub enum EnumVariantDiscriminantValue {
    I8(i8),
    I16(i16),
    I32(i32),
    I64(i64),
    I128(i128),
    U8(u8),
    U16(u16),
    U32(u32),
    U64(u64),
    U128(u128),
    ISize(isize),
    USize(usize),
}

impl Display for EnumVariantDiscriminantValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::I8(v) => write!(f, "{v}"),
            Self::I16(v) => write!(f, "{v}"),
            Self::I32(v) => write!(f, "{v}"),
            Self::I64(v) => write!(f, "{v}"),
            Self::I128(v) => write!(f, "{v}"),
            Self::U8(v) => write!(f, "{v}"),
            Self::U16(v) => write!(f, "{v}"),
            Self::U32(v) => write!(f, "{v}"),
            Self::U64(v) => write!(f, "{v}"),
            Self::U128(v) => write!(f, "{v}"),
            Self::ISize(v) => write!(f, "{v}"),
            Self::USize(v) => write!(f, "{v}"),
        }
    }
}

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

    pub fn from_bytes(type_: IntegerType, bytes: &[u8]) -> Result<Self> {
        let size = type_.byte_size();
        let bytes = bytes
            .get(..size)
            .context(ErrorLevel::Detailed, "not enough bytes")?;
        let value = match type_ {
            IntegerType::I8 => Self::I8(i8::from_ne_bytes(bytes.try_into().unwrap())),
            IntegerType::I16 => Self::I16(i16::from_ne_bytes(bytes.try_into().unwrap())),
            IntegerType::I32 => Self::I32(i32::from_ne_bytes(bytes.try_into().unwrap())),
            IntegerType::I64 => Self::I64(i64::from_ne_bytes(bytes.try_into().unwrap())),
            IntegerType::I128 => Self::I128(i128::from_ne_bytes(bytes.try_into().unwrap())),
            IntegerType::U8 => Self::U8(u8::from_ne_bytes(bytes.try_into().unwrap())),
            IntegerType::U16 => Self::U16(u16::from_ne_bytes(bytes.try_into().unwrap())),
            IntegerType::U32 => Self::U32(u32::from_ne_bytes(bytes.try_into().unwrap())),
            IntegerType::U64 => Self::U64(u64::from_ne_bytes(bytes.try_into().unwrap())),
            IntegerType::U128 => Self::U128(u128::from_ne_bytes(bytes.try_into().unwrap())),
            IntegerType::ISize => Self::ISize(isize::from_ne_bytes(bytes.try_into().unwrap())),
            IntegerType::USize => Self::USize(usize::from_ne_bytes(bytes.try_into().unwrap())),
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

    pub fn byte_size(self) -> usize {
        match self {
            EnumVariantDiscriminantValue::I8(_) => size_of::<i8>(),
            EnumVariantDiscriminantValue::I16(_) => size_of::<i16>(),
            EnumVariantDiscriminantValue::I32(_) => size_of::<i32>(),
            EnumVariantDiscriminantValue::I64(_) => size_of::<i64>(),
            EnumVariantDiscriminantValue::I128(_) => size_of::<i128>(),
            EnumVariantDiscriminantValue::U8(_) => size_of::<u8>(),
            EnumVariantDiscriminantValue::U16(_) => size_of::<u16>(),
            EnumVariantDiscriminantValue::U32(_) => size_of::<u32>(),
            EnumVariantDiscriminantValue::U64(_) => size_of::<u64>(),
            EnumVariantDiscriminantValue::U128(_) => size_of::<u128>(),
            EnumVariantDiscriminantValue::ISize(_) => size_of::<isize>(),
            EnumVariantDiscriminantValue::USize(_) => size_of::<usize>(),
        }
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
    pub fn parse(
        context: &InterpreterContext,
        enum_scope_path: &ScopePath,
        item: &syn::Variant,
        discriminant_type: IntegerType,
        previous_discriminant_value: Option<EnumVariantDiscriminantValue>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let fields =
            FieldsDefinitionKind::parse(context, enum_scope_path, &item.fields, error_level)?;

        Ok(EnumVariantDefinitionInfo {
            ident: item.ident.clone(),
            fields,
            discriminant: parse_discriminant_repr(
                context,
                enum_scope_path,
                item,
                discriminant_type,
                previous_discriminant_value,
                error_level,
            )?,
        })
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            ident: self.ident.clone(),
            discriminant: self.discriminant,
            fields: self
                .fields
                .substitute_params(context, span, mapping, error_level)?,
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
            self.enum_.type_params().clone(),
            false,
            self.clone().into(),
            fn_type,
            self.enum_scope_path().clone(),
        ))
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let enum_ = self
            .enum_
            .substitute_params(context, span, mapping, error_level)?;
        enum_.variant(&self.info.ident)
    }

    pub fn construct_fn_like_value(
        &self,
        args: &[MemoryRef],
        output_memory: &MemoryRef,
    ) -> Result<MemoryRef> {
        let FieldsDefinitionKind::Unnamed(fields) = &self.info.fields else {
            bail!(ErrorLevel::Detailed, "not a function-like variant");
        };
        ensure!(
            fields.len() == args.len(),
            ErrorLevel::Detailed,
            "field number mismatch"
        );
        let mut pos = 0;
        if self.enum_.has_discriminant_bytes() {
            let discriminant = self.info.discriminant.to_bytes();
            output_memory
                .slice(pos..pos + discriminant.len())?
                .set_from_slice(&discriminant)?;
            pos += discriminant.len();
        }
        for arg in args {
            output_memory.slice(pos..pos + arg.len())?.set_from(arg)?;
            pos += arg.len();
        }
        output_memory.slice(pos..)?.fill(0)?;
        Ok(output_memory.clone())
    }
}

fn parse_discriminant_repr(
    context: &InterpreterContext,
    enum_scope_path: &ScopePath,
    item: &syn::Variant,
    discriminant_type: IntegerType,
    previous: Option<EnumVariantDiscriminantValue>,
    error_level: ErrorLevel,
) -> Result<EnumVariantDiscriminantValue> {
    let Some((_eq, expr)) = &item.discriminant else {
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
            Arc::new(SynConst::Discriminant(item.clone())),
            None,
            discriminant_type.into(),
            enum_scope_path.clone(),
        ),
    )?;
    // TODO: deallocate
    let output_memory = context.memory.allocate(discriminant_type.byte_size(), 1)?;
    let value = execute_const_body2(context, &body, &output_memory, error_level)?;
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
        context: &InterpreterContext,
        error_level: ErrorLevel,
    ) -> Result<EnumVariantDefinition> {
        self.0.definition(context, error_level)
    }
}
