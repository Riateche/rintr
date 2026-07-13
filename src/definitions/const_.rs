//! `const` items.

use {
    crate::{
        ScopePath,
        binding::BindingFrameKind,
        context::InterpreterContext,
        definitions::GenericTypeParameter,
        executor::{ExpressionOutput, execute_expression, syn_type_to_type},
        name_resolver::PathContext,
        type_::{Type, TypeHint},
        value::ValueBox,
    },
    anyhow::Context,
    derive_more::From,
    indexmap::IndexMap,
    parking_lot::Mutex,
    serde::{Deserialize, Serialize},
    std::{
        hash::{Hash, Hasher},
        sync::Arc,
    },
    syn::Ident,
};

#[derive(Debug, Clone, PartialEq, From, Serialize, Deserialize)]
pub enum ConstItemKind {
    /// `const` item outside of an `impl`.
    Regular(#[serde(with = "serde_rc")] Arc<syn::ItemConst>),
    /// `const` item inside an `impl`.
    Impl {
        #[serde(with = "serde_rc")]
        item: Arc<syn::ImplItemConst>,
    },
}

impl From<syn::ItemConst> for ConstItemKind {
    fn from(value: syn::ItemConst) -> Self {
        Self::Regular(Arc::new(value))
    }
}

impl ConstItemKind {
    pub fn ident(&self) -> &Ident {
        match self {
            ConstItemKind::Regular(item) => &item.ident,
            ConstItemKind::Impl { item, .. } => &item.ident,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct ConstItemInner {
    parent_scope_path: ScopePath,
    item: ConstItemKind,
    #[serde(with = "serde_rc")]
    definition: Arc<Mutex<Option<ConstDefinition>>>,
}

/// Type namespace item corresponding to a `const`.
///
/// `ConstItem` is created and registered during scope initialization phase.
/// It can be used later at execution stage to obtain a `ConstDefinition`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstItem(#[serde(with = "serde_rc")] Arc<ConstItemInner>);

impl PartialEq for ConstItem {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl ConstItem {
    pub fn new(parent_scope_path: ScopePath, item: impl Into<ConstItemKind>) -> Self {
        Self(Arc::new(ConstItemInner {
            parent_scope_path,
            item: item.into(),
            definition: Arc::new(Mutex::new(None)),
        }))
    }

    #[expect(dead_code)]
    pub fn parent_scope_path(&self) -> &ScopePath {
        &self.0.parent_scope_path
    }

    pub fn item(&self) -> &ConstItemKind {
        &self.0.item
    }

    pub fn ident(&self) -> &syn::Ident {
        self.0.item.ident()
    }

    pub fn definition(&self, context: &InterpreterContext) -> anyhow::Result<ConstDefinition> {
        let mut lock = self.0.definition.lock();
        if let Some(value) = &*lock {
            return Ok(value.clone());
        }
        let definition = match &self.0.item {
            ConstItemKind::Regular(item) => {
                ConstDefinition::parse_non_impl(context, &self.0.parent_scope_path, item)?
            }
            ConstItemKind::Impl { item, .. } => {
                ConstDefinition::parse_impl(context, &self.0.parent_scope_path, item)?
            }
        };
        *lock = Some(definition.clone());
        Ok(definition)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct ConstDefinitionInner {
    parent_scope_path: ScopePath,
    ident: Ident,
    type_: Type,
    expr: syn::Expr,
}

/// `const` item with resolved types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstDefinition(#[serde(with = "serde_rc")] Arc<ConstDefinitionInner>);

impl PartialEq for ConstDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for ConstDefinition {}
impl Hash for ConstDefinition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl ConstDefinition {
    /// Parse a `const` item outside of an `impl`.
    pub fn parse_non_impl(
        context: &InterpreterContext,
        parent_scope_path: &ScopePath,
        item: &syn::ItemConst,
    ) -> anyhow::Result<Self> {
        let data = ConstDefinitionInner {
            parent_scope_path: parent_scope_path.clone(),
            ident: item.ident.clone(),
            type_: syn_type_to_type(
                context,
                parent_scope_path,
                &item.ty,
                PathContext::Declaration,
            )?,
            expr: (*item.expr).clone(),
        };

        Ok(Self(Arc::new(data)))
    }

    /// Parse a `const` item inside an `impl`.
    pub fn parse_impl(
        context: &InterpreterContext,
        parent_scope_path: &ScopePath,
        item: &syn::ImplItemConst,
    ) -> anyhow::Result<Self> {
        let data = ConstDefinitionInner {
            parent_scope_path: parent_scope_path.clone(),
            ident: item.ident.clone(),
            type_: syn_type_to_type(
                context,
                parent_scope_path,
                &item.ty,
                PathContext::Declaration,
            )?,
            expr: item.expr.clone(),
        };

        Ok(Self(Arc::new(data)))
    }

    /// Parse a `const` item inside a `trait`.
    pub fn parse_trait(
        context: &InterpreterContext,
        parent_scope_path: &ScopePath,
        item: &syn::TraitItemConst,
    ) -> anyhow::Result<Self> {
        let data = ConstDefinitionInner {
            parent_scope_path: parent_scope_path.clone(),
            ident: item.ident.clone(),
            type_: syn_type_to_type(
                context,
                parent_scope_path,
                &item.ty,
                PathContext::Declaration,
            )?,
            expr: item
                .default
                .clone()
                .context("missing default expr for trait const")?
                .1,
        };

        Ok(Self(Arc::new(data)))
    }

    #[expect(dead_code)]
    pub fn parent_scope_path(&self) -> &ScopePath {
        &self.0.parent_scope_path
    }

    pub fn ident(&self) -> &Ident {
        &self.0.ident
    }

    #[expect(dead_code)]
    pub fn type_(&self) -> &Type {
        &self.0.type_
    }

    #[expect(dead_code)]
    pub fn expr(&self) -> &syn::Expr {
        &self.0.expr
    }

    pub fn evaluate(
        &self,
        context: &mut InterpreterContext,
        generics: &IndexMap<GenericTypeParameter, Type>,
    ) -> anyhow::Result<ValueBox> {
        let frame = context
            .binding_frames
            .push_frame(BindingFrameKind::Const, self.0.parent_scope_path.clone());
        frame.set_generics(generics.clone());
        let value = execute_expression(
            context,
            &self.0.parent_scope_path,
            &self.0.expr,
            &TypeHint::Exact(self.0.type_.clone()),
        );
        context.binding_frames.pop_frame()?;
        match value? {
            ExpressionOutput::Value(value) => Ok(value),
            ExpressionOutput::Break(request) => Err(request.break_outside_loop_error().into()),
            ExpressionOutput::Continue(request) => {
                Err(request.continue_outside_loop_error().into())
            }
            ExpressionOutput::Return(request) => Err(request.return_outside_fn_error().into()),
        }
    }
}
