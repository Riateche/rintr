//! `enum` types.
use {
    crate::{
        binding::{BindingFrameKind, BindingFrames},
        context::InterpreterContext,
        definitions::{
            FieldsDefinitionKind, FunctionDefinition, TypeParameter, TypeParameters,
            bounds::Bounds, function::FunctionImplementation,
            generic_param::TypeParameterDefinition,
        },
        executor::{ExecutionContext, ExpressionOutput, execute_expression},
        scope_path::{EnumVariantPath, ScopePath},
        type_::{EnumType, FnType, IntegerType, Type, TypeHint},
        value::{EnumValue, FieldsValueKind, FnValue, ValueBox},
    },
    anyhow::{Context, bail, ensure},
    cadd::ops::Cadd,
    derive_more::From,
    indexmap::IndexMap,
    parking_lot::Mutex,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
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

    pub fn definition(&self, context: &InterpreterContext) -> anyhow::Result<EnumDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = EnumDefinition::parse(context, &self.0.enum_scope_path, self)?;
        *lock = Some(definition.clone());
        Ok(definition)
    }
}

fn parse_repr(attrs: &[syn::Attribute]) -> anyhow::Result<Option<IntegerType>> {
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
            })?;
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
    type_params: TypeParameterDefinition,
    // Use `IndexMap` to preserve declaration order.
    variants: IndexMap<Ident, EnumVariantDefinition>,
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
    ) -> anyhow::Result<Self> {
        let repr_discriminant_type = parse_repr(&item.0.syn_item.attrs)?;
        let discriminant_type = repr_discriminant_type.unwrap_or(IntegerType::ISize);
        let bounds = Bounds::parse(context, enum_scope_path, &item.0.syn_item.generics)?;
        let type_params = TypeParameterDefinition::new(item.type_params().to_vec(), bounds);
        let mut variants = IndexMap::default();
        let mut previous_discriminant_value = None;
        for variant_item in &item.0.syn_item.variants {
            let definition = EnumVariantDefinition::parse(
                context,
                enum_scope_path,
                variant_item,
                type_params.clone(),
                discriminant_type,
                previous_discriminant_value,
            )?;
            previous_discriminant_value = Some(definition.0.discriminant);
            variants.insert(variant_item.ident.clone(), definition);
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

    #[expect(dead_code)]
    pub fn discriminant_type(&self) -> IntegerType {
        self.0.discriminant_type
    }

    fn has_discriminant_bytes(&self) -> bool {
        self.0.repr_discriminant_type.is_some() || self.0.variants.len() > 1
    }

    pub fn byte_size(&self, context: &InterpreterContext) -> anyhow::Result<Option<usize>> {
        if self.0.variants.is_empty() {
            return Ok(Some(0));
        }
        let mut variant_sizes = Vec::new();
        for variant in self.0.variants.values() {
            let Some(size) = variant.fields().byte_size(context)? else {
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
    ) -> anyhow::Result<EnumValue> {
        if self.0.variants.is_empty() {
            bail!("enums with no variants have no valid value");
        }
        if !self.has_discriminant_bytes() {
            ensure!(self.0.variants.len() == 1);
            let variant = &self.0.variants[0];
            let fields = variant.fields().value_from_bytes(context, span, bytes)?;
            let value = EnumValue::new_validated(variant.clone(), Vec::new(), fields);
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
            .context("invalid discriminant value")?;
        let payload_byte_size = variant
            .fields()
            .byte_size(context)?
            .context("unsized type")?;

        let payload_bytes = bytes
            .get(discriminant_bytes..discriminant_bytes + payload_byte_size)
            .context("not enough bytes")?;

        let fields = variant
            .fields()
            .value_from_bytes(context, span, payload_bytes)?;
        let value = EnumValue::new_validated(variant.clone(), Vec::new(), fields);

        let total_byte_size = self.byte_size(context)?.context("unsized type")?;
        ensure!(bytes.len() == total_byte_size, "too many bytes");

        Ok(value)
    }

    #[expect(dead_code)]
    pub fn type_params(&self) -> &TypeParameterDefinition {
        &self.0.type_params
    }

    #[expect(dead_code)]
    pub fn variants(&self) -> &IndexMap<Ident, EnumVariantDefinition> {
        &self.0.variants
    }

    #[expect(dead_code)]
    pub fn enum_scope_path(&self) -> &ScopePath {
        &self.0.enum_scope_path
    }

    pub fn variant(&self, ident: &Ident) -> anyhow::Result<&EnumVariantDefinition> {
        self.0
            .variants
            .get(ident)
            .context("variant not found in enum")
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
    ) -> anyhow::Result<EnumVariantDefinition> {
        let item = context.scopes.enum_item(&self.0.path.enum_scope)?.clone();
        item.definition(context)?
            .variant(&self.0.path.variant)
            .cloned()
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

    pub fn next(self) -> anyhow::Result<Self> {
        let value = match self {
            Self::I8(value) => Self::I8(value.cadd(1)?),
            Self::I16(value) => Self::I16(value.cadd(1)?),
            Self::I32(value) => Self::I32(value.cadd(1)?),
            Self::I64(value) => Self::I64(value.cadd(1)?),
            Self::I128(value) => Self::I128(value.cadd(1)?),
            Self::U8(value) => Self::U8(value.cadd(1)?),
            Self::U16(value) => Self::U16(value.cadd(1)?),
            Self::U32(value) => Self::U32(value.cadd(1)?),
            Self::U64(value) => Self::U64(value.cadd(1)?),
            Self::U128(value) => Self::U128(value.cadd(1)?),
            Self::ISize(value) => Self::ISize(value.cadd(1)?),
            Self::USize(value) => Self::USize(value.cadd(1)?),
        };
        Ok(value)
    }

    pub fn from_bytes(type_: IntegerType, bytes: &[u8]) -> anyhow::Result<Self> {
        let size = type_.byte_size();
        let bytes = bytes.get(..size).context("not enough bytes")?;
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
}

#[derive(Debug, Serialize, Deserialize)]
pub struct EnumVariantDefinitionInner {
    enum_scope_path: ScopePath,
    ident: Ident,
    discriminant: EnumVariantDiscriminantValue,
    enum_params: TypeParameterDefinition,
    fields: FieldsDefinitionKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumVariantDefinition(#[serde(with = "serde_rc")] Arc<EnumVariantDefinitionInner>);

impl PartialEq for EnumVariantDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for EnumVariantDefinition {}
impl Hash for EnumVariantDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl EnumVariantDefinition {
    pub fn parse(
        context: &InterpreterContext,
        enum_scope_path: &ScopePath,
        item: &syn::Variant,
        enum_params: TypeParameterDefinition,
        discriminant_type: IntegerType,
        previous_discriminant_value: Option<EnumVariantDiscriminantValue>,
    ) -> anyhow::Result<Self> {
        Ok(Self(Arc::new(EnumVariantDefinitionInner {
            enum_scope_path: enum_scope_path.clone(),
            ident: item.ident.clone(),
            enum_params,
            fields: FieldsDefinitionKind::parse(context, enum_scope_path, &item.fields)?,
            discriminant: parse_discriminant_repr(
                context,
                enum_scope_path,
                item,
                discriminant_type,
                previous_discriminant_value,
            )?,
        })))
    }

    pub fn description_for_error(&self) -> String {
        let text = match &self.0.fields {
            FieldsDefinitionKind::Named { .. } => "struct variant",
            FieldsDefinitionKind::Unnamed(_) => "tuple variant",
            FieldsDefinitionKind::Unit => "unit variant",
        };
        format!("{} `{}::{}`", text, self.0.enum_scope_path, self.0.ident)
    }

    pub fn fields(&self) -> &FieldsDefinitionKind {
        &self.0.fields
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn enum_scope_path(&self) -> &ScopePath {
        &self.0.enum_scope_path
    }

    pub fn enum_params(&self) -> &TypeParameterDefinition {
        &self.0.enum_params
    }

    pub fn as_type(&self) -> EnumType {
        EnumType::new(
            self.0.enum_scope_path.clone(),
            self.0
                .enum_params
                .type_parameters()
                .iter()
                .cloned()
                .map(Type::GenericParameter)
                .collect(),
        )
    }

    pub fn as_value(&self, type_hint: &TypeHint) -> Option<ValueBox> {
        match &self.0.fields {
            FieldsDefinitionKind::Named { .. } => None,
            FieldsDefinitionKind::Unnamed(fields) => {
                let fn_type = FnType::new(
                    fields.iter().map(|f| f.type_().clone()).collect(),
                    Type::Enum(EnumType::new(
                        self.0.enum_scope_path.clone(),
                        self.0
                            .enum_params
                            .type_parameters()
                            .iter()
                            .cloned()
                            .map(Type::GenericParameter)
                            .collect(),
                    )),
                );
                let variant_definition = self.clone();
                let params = TypeParameters::from(self.0.enum_params.clone());
                let func = FunctionDefinition::new(
                    self.ident().clone(),
                    params.clone(),
                    false,
                    FunctionImplementation::VariantConstructor {
                        variant: variant_definition.clone(),
                        generics: params,
                    },
                    fn_type,
                    self.enum_scope_path().clone(),
                );
                Some(ValueBox::new(FnValue(func)))
            }
            FieldsDefinitionKind::Unit => {
                let mut generics = None;
                if !self.0.enum_params.is_empty() {
                    match type_hint {
                        TypeHint::Exact(expected_type) | TypeHint::Likely(expected_type) => {
                            if let Type::Enum(expected_type) = expected_type {
                                if expected_type.enum_scope_path() == &self.0.enum_scope_path
                                    && expected_type.generics().len()
                                        == self.0.enum_params.type_parameters().len()
                                {
                                    generics = Some(expected_type.generics().to_vec());
                                }
                            }
                        }
                        TypeHint::Infer => {}
                    }
                }
                let generics = generics
                    .unwrap_or_else(|| self.0.enum_params.type_parameters_as_types().collect());
                let value = EnumValue::new_validated(self.clone(), generics, FieldsValueKind::Unit);
                Some(ValueBox::new(value))
            }
        }
    }
}

fn parse_discriminant_repr(
    context: &InterpreterContext,
    enum_scope_path: &ScopePath,
    item: &syn::Variant,
    discriminant_type: IntegerType,
    previous: Option<EnumVariantDiscriminantValue>,
) -> anyhow::Result<EnumVariantDiscriminantValue> {
    let Some((_eq, expr)) = &item.discriminant else {
        if let Some(previous) = previous {
            return previous.next();
        } else {
            return Ok(EnumVariantDiscriminantValue::zero(discriminant_type));
        }
    };

    let type_hint = TypeHint::Exact(discriminant_type.into());

    let mut binding_frames = BindingFrames::new();
    binding_frames.push_frame(BindingFrameKind::Const, enum_scope_path.clone());
    let execution_context = ExecutionContext {
        interpreter: context,
        binding_frames: &mut binding_frames,
    };
    // Using generics in discriminant values is forbidden,
    // so we don't need to add them to the frame.
    // (We can do it later to improve error message.)
    let value = execute_expression(execution_context, enum_scope_path, expr, &type_hint);
    binding_frames.pop_frame()?;
    let value = match value? {
        ExpressionOutput::Value(value) => value,
        ExpressionOutput::Break(request) => bail!(request.break_outside_loop_error()),
        ExpressionOutput::Continue(request) => bail!(request.continue_outside_loop_error()),
        ExpressionOutput::Return(request) => bail!(request.return_outside_fn_error()),
    };
    let value = value.try_read(expr)?;
    let value = match discriminant_type {
        IntegerType::I8 => (*value.downcast_ref::<i8>().context("type mismatch")?).into(),
        IntegerType::I16 => (*value.downcast_ref::<i16>().context("type mismatch")?).into(),
        IntegerType::I32 => (*value.downcast_ref::<i32>().context("type mismatch")?).into(),
        IntegerType::I64 => (*value.downcast_ref::<i64>().context("type mismatch")?).into(),
        IntegerType::I128 => (*value.downcast_ref::<i128>().context("type mismatch")?).into(),
        IntegerType::U8 => (*value.downcast_ref::<u8>().context("type mismatch")?).into(),
        IntegerType::U16 => (*value.downcast_ref::<u16>().context("type mismatch")?).into(),
        IntegerType::U32 => (*value.downcast_ref::<u32>().context("type mismatch")?).into(),
        IntegerType::U64 => (*value.downcast_ref::<u64>().context("type mismatch")?).into(),
        IntegerType::U128 => (*value.downcast_ref::<u128>().context("type mismatch")?).into(),
        IntegerType::ISize => (*value.downcast_ref::<isize>().context("type mismatch")?).into(),
        IntegerType::USize => (*value.downcast_ref::<usize>().context("type mismatch")?).into(),
    };

    Ok(value)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    ) -> anyhow::Result<EnumVariantDefinition> {
        self.0.definition(context)
    }
}
