use {
    crate::{
        analysis::{
            LocalBindingIdent, context::AnalysisContext, expression::Expression, local::Local,
        },
        context::InterpreterContext,
        error::{ErrorLevel, Result},
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::{Token, spanned::Spanned},
    tracing::error,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Statement {
    Local(Box<Local>),
    Expr(Box<Expression>, Option<Token![;]>),
    Drop(LocalBindingIdent),
}

impl Statement {
    pub fn new(
        syn_repr: syn::Stmt,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Option<Statement>> {
        match syn_repr {
            syn::Stmt::Local(local) => Ok(Some(Self::Local(Box::new(Local::new(local, context)?)))),
            syn::Stmt::Item(_) => Ok(None),
            syn::Stmt::Macro(stmt_macro) => {
                // Macro statements are plain expression statements; the expression layer
                // is the only place that knows how to handle a macro invocation.
                let expr = syn::Expr::Macro(syn::ExprMacro {
                    attrs: stmt_macro.attrs.clone(),
                    mac: stmt_macro.mac.clone(),
                });
                Ok(Some(Self::Expr(
                    Box::new(Expression::new(expr, context)?),
                    stmt_macro.semi_token,
                )))
            }
            syn::Stmt::Expr(expr, semi) => Ok(Some(Self::Expr(
                Box::new(Expression::new(expr, context)?),
                semi,
            ))),
        }
    }

    /// Returns `true` if the statement is [`Expr`].
    ///
    /// [`Expr`]: Statement::Expr
    #[must_use]
    #[allow(dead_code)]
    pub fn is_expr(&self) -> bool {
        matches!(self, Self::Expr(..))
    }

    /// Returns `true` if the statement is [`Local`].
    ///
    /// [`Local`]: Statement::Local
    #[must_use]
    #[allow(dead_code)]
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local(..))
    }

    pub fn as_expr(&self) -> Option<(&Expression, Option<&Token![;]>)> {
        match self {
            Statement::Local(_) | Statement::Drop(_) => None,
            Statement::Expr(expression, semi) => Some((expression, semi.as_ref())),
        }
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(match self {
            Statement::Local(local) => Statement::Local(Box::new(local.substitute_params(
                context,
                span,
                mapping,
                error_level,
            )?)),
            Statement::Expr(expression, semi) => Statement::Expr(
                Box::new(expression.substitute_params(context, span, mapping, error_level)?),
                semi.clone(),
            ),
            Statement::Drop(local) => Statement::Drop(local.clone()),
        })
    }

    /// Creates a copy of `self` with the following modifications:
    /// * All temporaries are bound to a new local ident.
    /// * All required drop operations are inserted.
    /// * All value-bearing returns from blocks (`return x`, `break x`, and
    ///   implicit return by the last expression without semicolon) are converted
    ///   to assignment and/or value-less control flow operation (`return`, `break`).
    pub fn with_temps_and_drops(
        &self,
        context: &mut AnalysisContext<'_>,
        is_last: bool,
    ) -> Result<Vec<Self>> {
        match self {
            Statement::Local(local) => {
                // TODO: handle init, diverge
                Ok(vec![Statement::Local(local.clone())])
            }
            Statement::Expr(expression, semi) => {
                let mut expression = (**expression).clone();
                let mut locals = expression.lift_temporaries(context);

                let new_expression = if is_last && semi.is_none() {
                    let output = context.current_block_output()?;
                    let new_expression = Expression::new_assign(output.clone(), expression);
                    Some(Statement::Expr(Box::new(new_expression), semi.clone()))
                } else {
                    let ident = context.create_temporary(
                        expression.syn_repr.span().into_owned(),
                        expression.type_.clone(),
                    );
                    locals.push(Local::new_temporary(ident.clone(), expression));
                    None
                };

                // Temporaries within a statement generally live until the end of
                // the statement (unless temporary lifetime extension applies).
                let mut drops = Vec::new();
                for local in &locals {
                    let Some(binding) = local.pattern.kind().as_new_binding() else {
                        error!("non-binding pattern in generated locals");
                        continue;
                    };
                    drops.push(Statement::Drop(binding.ident().clone()));
                }

                Ok(locals
                    .into_iter()
                    .map(Box::new)
                    .map(Statement::Local)
                    .chain(new_expression)
                    .chain(drops)
                    .collect())
            }
            Statement::Drop(ident) => Ok(vec![Statement::Drop(ident.clone())]),
        }
    }
}
