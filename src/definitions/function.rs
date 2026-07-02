use {
    crate::{
        context::InterpreterContext,
        definitions::{EnumVariantDefinition, StructDefinition},
        executor::{syn_return_type_to_type, syn_type_to_type},
        parser::ItemFnNoBody,
        value::FnValue,
    },
    anyhow::{Context, bail},
    derive_more::From,
    parking_lot::Mutex,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, sync::Arc},
    syn::{Ident, spanned::Spanned},
};

use crate::{scope_path::ScopePath, type_::FnType, value::ValueBox};

#[derive(Debug, Clone, PartialEq, From, Serialize, Deserialize)]
pub enum FunctionItemKind {
    Regular(syn::ItemFn),
    NoBody(ItemFnNoBody),
}

#[derive(Debug, Serialize, Deserialize)]
struct FunctionItemInner {
    fn_scope_path: ScopePath,
    item: FunctionItemKind,
    #[serde(with = "serde_rc")]
    definition: Arc<Mutex<Option<FunctionDefinition>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionItem(#[serde(with = "serde_rc")] Arc<FunctionItemInner>);

impl PartialEq for FunctionItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl FunctionItem {
    pub fn new(fn_scope_path: ScopePath, item: impl Into<FunctionItemKind>) -> Self {
        Self(Arc::new(FunctionItemInner {
            fn_scope_path,
            item: item.into(),
            definition: Arc::new(Mutex::new(None)),
        }))
    }

    pub fn ident(&self) -> &Ident {
        match &self.0.item {
            FunctionItemKind::Regular(item) => &item.sig.ident,
            FunctionItemKind::NoBody(item) => &item.sig.ident,
        }
    }

    pub fn scope_path(&self) -> &ScopePath {
        &self.0.fn_scope_path
    }

    pub fn definition(&self, context: &InterpreterContext) -> anyhow::Result<FunctionDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = match &self.0.item {
            FunctionItemKind::Regular(item) => FunctionDefinition::parse(
                context,
                &self
                    .scope_path()
                    .parent()
                    .context("invalid function path")?,
                item,
            )?,
            FunctionItemKind::NoBody(item) => {
                bail!("cannot call function without body: {}", item.sig.ident)
            }
        };

        *lock = Some(definition.clone());
        Ok(definition)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct FunctionDefinitionInner {
    ident: Ident,
    is_test: bool,
    implementation: FunctionImplementation,
    fn_type: FnType,
    /// Definition scope. Used as a parent scope for the block when executing the function.
    scope_path: ScopePath,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionDefinition(#[serde(with = "serde_rc")] Arc<FunctionDefinitionInner>);

impl PartialEq for FunctionDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for FunctionDefinition {}
impl std::hash::Hash for FunctionDefinition {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl FunctionDefinition {
    pub fn parse(
        context: &InterpreterContext,
        scope_path: &ScopePath,
        item: &syn::ItemFn,
    ) -> anyhow::Result<Self> {
        // if !item.sig.generics.params.is_empty() {
        //     bail!("skipping generic function");
        // }
        let arguments = item
            .sig
            .inputs
            .iter()
            .filter_map(|arg| match arg {
                syn::FnArg::Typed(pt) => Some(syn_type_to_type(context, scope_path, &pt.ty)),
                _ => None,
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let return_type = syn_return_type_to_type(context, scope_path, &item.sig.output)?;
        Ok(FunctionDefinition::new(
            item.sig.ident.clone(),
            item.attrs.iter().any(|a| a.path().is_ident("test")),
            FunctionImplementation::Normal(Box::new(item.clone())),
            FnType::new(arguments, return_type),
            scope_path.clone(),
        ))
    }

    pub fn new(
        ident: Ident,
        is_test: bool,
        implementation: FunctionImplementation,
        fn_type: FnType,
        scope_path: ScopePath,
    ) -> Self {
        Self(Arc::new(FunctionDefinitionInner {
            ident,
            is_test,
            implementation,
            fn_type,
            scope_path,
        }))
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    pub fn is_test(&self) -> bool {
        self.0.is_test
    }

    pub fn implementation(&self) -> &FunctionImplementation {
        &self.0.implementation
    }

    pub fn fn_type(&self) -> &FnType {
        &self.0.fn_type
    }

    pub fn scope_path(&self) -> &ScopePath {
        &self.0.scope_path
    }

    pub fn as_value(&self) -> ValueBox {
        ValueBox::new(FnValue(self.clone()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FunctionImplementation {
    Normal(Box<syn::ItemFn>),
    VariantConstructor(EnumVariantDefinition),
    StructConstructor(StructDefinition),
}

impl FunctionImplementation {
    pub fn ident_span(&self) -> Cow<'_, Span> {
        match self {
            FunctionImplementation::Normal(item_fn) => item_fn.sig.inputs.span(),
            FunctionImplementation::VariantConstructor(definition) => {
                Cow::Borrowed(definition.ident().span())
            }
            FunctionImplementation::StructConstructor(definition) => {
                Cow::Borrowed(definition.ident().span())
            }
        }
    }
}
