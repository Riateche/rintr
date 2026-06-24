use {
    crate::{
        ScopePath,
        context::InterpreterContext,
        executor::{ExpressionOutput, execute_expression, syn_type_to_type},
        type_::Type,
        value::ValueBox,
    },
    std::sync::Arc,
    syn::Ident,
};

#[derive(Debug)]
struct ConstDefinitionInner {
    parent_scope: ScopePath,
    ident: Ident,
    type_: Type,
    expr: syn::Expr,
}

#[derive(Debug, Clone)]
pub struct ConstDefinition(Arc<ConstDefinitionInner>);

impl PartialEq for ConstDefinition {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for ConstDefinition {}
impl std::hash::Hash for ConstDefinition {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl ConstDefinition {
    pub fn parse(
        context: &InterpreterContext,
        scope_path: &ScopePath,
        item: &syn::ItemConst,
    ) -> anyhow::Result<Self> {
        let data = ConstDefinitionInner {
            parent_scope: scope_path.clone(),
            ident: item.ident.clone(),
            type_: syn_type_to_type(context, scope_path, &item.ty)?,
            expr: (*item.expr).clone(),
        };

        Ok(Self(Arc::new(data)))
    }

    pub fn parse_impl(
        context: &InterpreterContext,
        scope_path: &ScopePath,
        item: &syn::ImplItemConst,
    ) -> anyhow::Result<Self> {
        let data = ConstDefinitionInner {
            parent_scope: scope_path.clone(),
            ident: item.ident.clone(),
            type_: syn_type_to_type(context, scope_path, &item.ty)?,
            expr: item.expr.clone(),
        };

        Ok(Self(Arc::new(data)))
    }

    #[expect(dead_code)]
    pub fn parent_scope(&self) -> &ScopePath {
        &self.0.parent_scope
    }

    #[expect(dead_code)]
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

    pub fn evaluate(&self, context: &mut InterpreterContext) -> anyhow::Result<ValueBox> {
        let value = execute_expression(
            context,
            &self.0.parent_scope,
            &self.0.expr,
            Some(&self.0.type_),
        )?;
        match value {
            ExpressionOutput::Value(value) => Ok(value),
            ExpressionOutput::Break(request) => Err(request.break_outside_loop_error().into()),
            ExpressionOutput::Continue(request) => {
                Err(request.continue_outside_loop_error().into())
            }
            ExpressionOutput::Return(request) => Err(request.return_outside_fn_error().into()),
        }
    }
}
