use {
    crate::{
        Context, Result, bail,
        definitions::{SubstitutionContext, TraitPath},
        ensure,
        error::{ErrorLevel, ResultCollector},
        scope_path::ScopePath,
        scoped,
        type_::{FnType, RefType, Type},
        type_check::{
            block::Block,
            context::{AnalysisContext, BreakTarget},
            expression::{Expression, call::CallExpression},
            pattern::{BindingMode, Pattern},
        },
        well_known::WELL_KNOWN,
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::Ident,
};

/// `for pattern in iterable { .. }`.
///
/// What the source wrote, plus the two methods the iterator protocol dispatches to.
/// Binding those methods needs to happen here: lowering happens once per function, before any
/// type arguments are applied, so it cannot pick an impl.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct ForLoopExpression {
    pub iterable: Box<Expression>,
    pub pattern: Pattern,
    pub body: Block,
    /// `IntoIterator::into_iter`, as a callable of type `fn(Iterable) -> Iterator`.
    pub into_iter: Box<Expression>,
    /// `Iterator::next`, as a callable of type `fn(&mut Iterator) -> Option<Item>`.
    pub next: Box<Expression>,
    /// The scope holding the pattern and the body, as assigned by scope initialization.
    ///
    /// The iterable is not in it: it is evaluated before the pattern binds anything.
    pub scope: ScopePath,
    pub label: Option<syn::Label>,
    pub span: Span,
}

impl ForLoopExpression {
    pub fn new(
        span: &Span,
        label: Option<&syn::Label>,
        pat: &syn::Pat,
        scope: &ScopePath,
        iterator: &scoped::Expr,
        body: &scoped::Block,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let iterable = Expression::new(iterator, context)?;
        // Both callables are attributed to the iterable: it is the type that has to
        // implement the traits, so it is what a failure to resolve them should point at.
        let callable_span = iterable.span.clone();
        let into_iter = bind_trait_method(
            &WELL_KNOWN.traits.into_iterator,
            "into_iter",
            &callable_span,
            context,
        )?;
        let next = bind_trait_method(&WELL_KNOWN.traits.iterator, "next", &callable_span, context)?;

        let mut new_context = context.enter_scope(scope);
        let pattern = Pattern::new(pat.clone(), &mut new_context)?;
        let body = Block::new(body, &mut new_context)?;
        drop(new_context);

        Ok(Self {
            iterable: Box::new(iterable),
            pattern,
            body,
            into_iter,
            next,
            scope: scope.clone(),
            label: label.cloned(),
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        results.add(self.iterable.resolve(context));
        // Everything downstream reads the type `into_iter` returns, so once it cannot be
        // bound they have nothing left to say that it has not said already.
        let into_iter = self.into_iter.resolve(context);
        if into_iter.is_ok() {
            results.add(self.next.resolve(context));
            results.add(self.equalize_iter_types(context));
        }
        results.add(into_iter);
        // A `for` loop always produces `()`, so a `break` leaving it has no value to check
        // against it.
        let mut new_context = context.enter_break_target(
            &self.scope,
            BreakTarget::unit_loop(self.label.clone().map(Into::into)),
        );
        results.add(
            self.pattern
                .resolve(&mut new_context, Some(BindingMode::Move)),
        );
        results.add(self.body.resolve(&mut new_context, None));
        drop(new_context);
        let (last_expr_type, last_expr_span) = self.body.returned_expr_type();
        results.add(context.equalize_types(&last_expr_type, &last_expr_span, &Type::UNIT, None));
        results.add(context.equalize_types(self_type, &self.span, &Type::UNIT, None));
        results.into()
    }

    /// Feed each step of the protocol into the next.
    ///
    /// `into_iter` takes the iterable and hands back the iterator, `next` borrows that and
    /// hands back the item. Equalizing the two signatures along that chain is what picks
    /// both impls and what gives the pattern its type -- there is nothing else to infer
    /// from, since the source names only the iterable.
    fn equalize_iter_types(&self, context: &mut AnalysisContext<'_>) -> Result<()> {
        let error_level = context.error_level;
        let into_iter = signature(&self.into_iter)?;
        let next = signature(&self.next)?;
        let [iterable_argument] = into_iter.arguments() else {
            bail!(error_level, "`IntoIterator::into_iter` takes one argument");
        };
        let [receiver] = next.arguments() else {
            bail!(error_level, "`Iterator::next` takes one argument");
        };
        let mut results = ResultCollector::new(error_level, &self.span);
        results.add(context.equalize_types(
            iterable_argument,
            &self.iterable.span,
            &self.iterable.type_,
            Some(&self.iterable.span),
        ));
        results.add(context.equalize_types(
            receiver,
            &self.iterable.span,
            &RefType::new(into_iter.return_type().clone(), true).into(),
            None,
        ));
        results.add(context.equalize_types(
            &self.pattern.type_,
            &self.pattern.syn_repr.span(),
            item_type(next.return_type(), error_level)?,
            Some(&self.iterable.span),
        ));
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            iterable: Box::new(self.iterable.substitute_params(context)?),
            pattern: self.pattern.substitute_params(context)?,
            body: self.body.substitute_params(context)?,
            into_iter: Box::new(self.into_iter.substitute_params(context)?),
            next: Box::new(self.next.substitute_params(context)?),
            scope: self.scope.clone(),
            label: self.label.clone(),
            span: self.span.clone(),
        })
    }
}

/// The signature of one of the bound callables.
fn signature(callable: &Expression) -> Result<&FnType> {
    callable.type_.as_fn().context(
        ErrorLevel::Detailed,
        "`for` loop callable is not a function",
    )
}

/// The trait method a `for` loop dispatches to, as a callable whose impl is left to
/// inference -- the same way `?` binds `Try::branch`.
fn bind_trait_method(
    trait_path: &TraitPath,
    method_name: &str,
    span: &Span,
    context: &mut AnalysisContext<'_>,
) -> Result<Box<Expression>> {
    let trait_ = context
        .definitions
        .item_graph
        .trait_item(trait_path)?
        .definition(context.definitions, context.error_level)?;
    let method = trait_
        .item(&Ident::new(method_name, Span::call_site()))?
        .as_method()
        .with_context(context.error_level, || {
            format!("`{trait_path}::{method_name}` must be a method")
        })?;
    Ok(
        CallExpression::from_method(method, Vec::new(), span, span, span, false, None, context)?
            .callable,
    )
}

/// The `Item` of the `Option<Item>` that `Iterator::next` returns.
pub(super) fn item_type(next_return_type: &Type, error_level: ErrorLevel) -> Result<&Type> {
    let Type::Enum(option) = next_return_type else {
        bail!(error_level, "`Iterator::next` does not return an enum");
    };
    ensure!(
        option.enum_scope_path() == &WELL_KNOWN.types.option,
        error_level,
        "`Iterator::next` does not return `Option`"
    );
    let [item] = option.params() else {
        bail!(error_level, "`Option` takes one parameter");
    };
    item.as_type()
        .context(error_level, "`Option`'s parameter is not a type")
}
