use {
    crate::{
        Context, Result, ScopePath,
        definitions::SubstitutionContext,
        ensure,
        error::ResultCollector,
        scoped::{self, ClosureSpans},
        type_::{ClosureType, Type},
        type_check::{
            Pattern,
            context::{AnalysisContext, Closure, MAX_STRENGTH},
            expression::Expression,
            pattern::BindingMode,
        },
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::{Token, punctuated::Punctuated},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClosureExpression {
    pub scope_path: ScopePath,
    pub move_: Option<Token![move]>,
    pub arguments: Vec<Pattern>,
    pub body: Box<Expression>,
    #[serde(with = "serde_rc")]
    pub spans: Arc<ClosureSpans>,
}

impl ClosureExpression {
    pub fn new(
        spans: &Arc<ClosureSpans>,
        scope_path: &ScopePath,
        move_: Option<&Token![move]>,
        inputs: &Punctuated<syn::Pat, Token![,]>,
        return_type: &syn::ReturnType,
        body: &scoped::Expr,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let return_type = match return_type {
            syn::ReturnType::Default => context.create_unknown_type().into(),
            syn::ReturnType::Type(_, type_) => context.parse_type(type_)?,
        };
        let mut new_context = context.enter_scope(scope_path);
        let mut arguments = Vec::new();
        let mut argument_types = Vec::new();
        for argument in inputs {
            // A closure parameter carries its own type annotation.
            // The annotation goes to the descriptor, which `resolve`
            // equalizes the pattern against -- so an annotated parameter needs no inferring,
            // and a wrong argument is reported against the annotation.
            let (pattern, declared_type) = match argument {
                syn::Pat::Type(argument) => {
                    (&*argument.pat, Some(new_context.parse_type(&argument.ty)?))
                }
                argument => (argument, None),
            };
            let pattern = Pattern::new(pattern.clone(), &mut new_context)?;
            argument_types.push(declared_type.unwrap_or_else(|| pattern.type_.clone()));
            arguments.push(pattern);
        }
        let closure = Closure {
            type_: ClosureType::new(scope_path.clone()),
            arguments: argument_types,
            return_type,
            move_: move_.cloned(),
            spans: spans.clone(),
        };
        let body = Expression::new(body, &mut new_context)?;
        let old = new_context.closures.insert(scope_path.clone(), closure);
        ensure!(
            old.is_none(),
            new_context.error_level,
            "duplicate closure scope"
        );
        Ok(Self {
            spans: spans.clone(),
            scope_path: scope_path.clone(),
            move_: move_.cloned(),
            arguments,
            body: Box::new(body),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.spans.full);
        let closure = context
            .closures
            .get(&self.scope_path)
            .context(context.error_level, "missing registered closure")?
            .clone();
        let mut new_context =
            context.enter_closure_scope(&self.scope_path, closure.return_type.clone());
        for (argument, arg_type) in self.arguments.iter_mut().zip(&closure.arguments) {
            results.add(argument.resolve(&mut new_context, Some(BindingMode::Move)));
            new_context.equalize_types(
                &argument.type_,
                &argument.syn_repr.span(),
                arg_type,
                None,
            )?;
        }
        results.add(self.body.resolve(&mut new_context));
        // `!` coerces to every type, so a diverging body says nothing about what the closure
        // returns: in `|| { return 3u32; }` the `return` is what says `u32`, and pinning the
        // return type to `!` here would leave the two disagreeing. Only once inference has
        // run out of other sources, `!` can be selected.
        // Two inference variables are no more informative: unifying them
        // would let whichever resolves first speak for both.
        let body_decides_return_type = if self.body.type_.is_never() {
            // Committing at the point the loop commits its other defaults, so that the
            // iteration which does it still counts as progress and the closure gets a pass
            // to settle in. Waiting for the last one would report the return type as
            // uninferable instead.
            new_context.strength >= MAX_STRENGTH || new_context.ensure_full_resolution
        } else {
            !self.body.type_.is_inference_variable() || !closure.return_type.is_inference_variable()
        };
        if body_decides_return_type {
            new_context.equalize_types(
                &self.body.type_,
                &self.body.span,
                &closure.return_type,
                None,
            )?;
        }
        new_context.equalize_types(
            &closure.type_.clone().into(),
            &self.spans.full,
            self_type,
            None,
        )?;

        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            arguments: self
                .arguments
                .iter()
                .map(|arg| arg.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            body: Box::new(self.body.substitute_params(context)?),
            scope_path: self.scope_path.clone(),
            move_: self.move_.clone(),
            spans: self.spans.clone(),
        })
    }
}
