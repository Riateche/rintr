//! Built-in macro invocations.
//!
//! Only the handful of macros the interpreter implements natively is recognized.
//! Everything else is rejected during analysis: there is no macro expansion, so a
//! call we don't know about can never be executed.

use {
    crate::{
        analysis::{context::AnalysisContext, expression::Expression},
        bail,
        context::InterpreterContext,
        ensure,
        error::{Context, Error, ErrorId, ErrorLevel, Result, ResultCollector, unsupported},
        execution::{ExecutionContext, ExpressionOutput, ExpressionOutput2},
        pass_control_flow, pass_control_flow2,
        type_::Type,
    },
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::{punctuated::Punctuated, spanned::Spanned},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MacroKind {
    /// `println!("{}", value)`
    Println,
    /// `assert!(condition)`
    Assert,
    /// `assert_eq!(left, right)`
    AssertEq,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MacroExpression {
    pub kind: MacroKind,
    /// Arguments that produce a value, in evaluation order. The format string of
    /// `println!` is validated during analysis and is not kept here.
    pub arguments: Vec<Expression>,
    pub syn_repr: syn::Macro,
}

impl MacroExpression {
    pub fn new(syn_repr: syn::Macro, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let kind = if syn_repr.path.is_ident("println") {
            MacroKind::Println
        } else if syn_repr.path.is_ident("assert") {
            MacroKind::Assert
        } else if syn_repr.path.is_ident("assert_eq") {
            MacroKind::AssertEq
        } else {
            let name = syn_repr
                .path
                .get_ident()
                .map_or_else(|| "?".to_string(), |ident| ident.to_string());
            bail!(unsupported(
                &syn_repr.path,
                format!("macro `{name}`"),
                context.error_level
            ));
        };

        let args = syn_repr
            .parse_body_with(Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated)
            .map_err(|e| {
                Error::new(
                    ErrorId::SyntaxError,
                    &e.span(),
                    e.to_string(),
                    "invalid syntax",
                    context.error_level,
                )
            })?;

        let value_args: Vec<&syn::Expr> = match kind {
            MacroKind::Println => {
                if args.len() != 2 {
                    bail!(unsupported(
                        &syn_repr,
                        "only `println!(\"{}\", x)` form is supported for now",
                        context.error_level
                    ));
                }
                let format_str = match &args[0] {
                    syn::Expr::Lit(syn::ExprLit {
                        lit: syn::Lit::Str(s),
                        ..
                    }) => s.value(),
                    _ => bail!(unsupported(
                        &args[0],
                        "first argument to `println!` must be a string literal",
                        context.error_level,
                    )),
                };
                if format_str != "{}" {
                    bail!(unsupported(
                        &args[0],
                        "only `\"{}\"` format string is supported for now",
                        context.error_level
                    ));
                }
                vec![&args[1]]
            }
            MacroKind::Assert => {
                if args.len() != 1 {
                    bail!(context.error_level, "assert! takes 1 argument");
                }
                vec![&args[0]]
            }
            MacroKind::AssertEq => {
                if args.len() != 2 {
                    bail!(context.error_level, "assert_eq! takes 2 arguments");
                }
                vec![&args[0], &args[1]]
            }
        };

        Ok(Self {
            kind,
            arguments: value_args
                .into_iter()
                .map(|arg| Expression::new(arg.clone(), context))
                .collect::<Result<_>>()?,
            syn_repr,
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.syn_repr.span());
        for argument in &mut self.arguments {
            results.add(argument.resolve(context));
        }
        match self.kind {
            // `println!` accepts anything that can be displayed.
            MacroKind::Println => {}
            MacroKind::Assert => {
                if let Some(condition) = self.arguments.first() {
                    results.add(context.equalize_types(
                        &condition.type_,
                        &condition.syn_repr.span(),
                        &Type::BOOL,
                        None,
                    ));
                }
            }
            MacroKind::AssertEq => {
                if let [left, right] = self.arguments.as_slice() {
                    results.add(context.equalize_types(
                        &right.type_,
                        &right.syn_repr.span(),
                        &left.type_,
                        Some(&left.syn_repr.span()),
                    ));
                }
            }
        }
        results.add(context.equalize_types(self_type, &self.syn_repr.span(), &Type::UNIT, None));
        results.into()
    }

    pub fn execute(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput> {
        let mut values = Vec::with_capacity(self.arguments.len());
        for argument in &self.arguments {
            values.push(pass_control_flow!(argument.execute(context)?));
        }
        let displayed = values
            .iter()
            .map(|value| value.display().map_err(|e| e.with_span(&self.syn_repr)))
            .collect::<Result<Vec<_>>>()?;

        match self.kind {
            MacroKind::Println => {
                let mut output = displayed
                    .into_iter()
                    .next()
                    .context(context.error_level, "missing argument for `println!`")?;
                output.push('\n');
                context.interpreter.print_to_stdout(output)?;
            }
            MacroKind::Assert => {
                let value = values
                    .first()
                    .context(context.error_level, "missing argument for `assert!`")?;
                let value = value
                    .with(&self.syn_repr, |value| {
                        value.downcast_ref::<bool>().copied()
                    })?
                    .context(context.error_level, "assert expected bool")?;
                ensure!(value, context.error_level, "assertion failed");
            }
            MacroKind::AssertEq => {
                let [left, right] = displayed.as_slice() else {
                    crate::bail!(context.error_level, "assert_eq! takes 2 arguments");
                };
                ensure!(
                    left == right,
                    context.error_level,
                    "assertion failed: `(left == right)`\n  left: `{left}`\n right: `{right}`"
                );
            }
        }
        Ok(ExpressionOutput::unit())
    }

    pub fn execute2(&self, context: &mut ExecutionContext<'_, '_>) -> Result<ExpressionOutput2> {
        let mut values = Vec::with_capacity(self.arguments.len());
        for argument in &self.arguments {
            values.push(pass_control_flow2!(argument.execute2(context)?));
        }
        let displayed = values
            .iter()
            .zip(&self.arguments)
            .map(|(value, arg)| {
                arg.type_
                    .display(value, context.interpreter, &arg.syn_repr.span())
            })
            .collect::<Result<Vec<_>>>()?;

        match self.kind {
            MacroKind::Println => {
                let mut output = displayed
                    .into_iter()
                    .next()
                    .context(context.error_level, "missing argument for `println!`")?;
                output.push('\n');
                context.interpreter.print_to_stdout(output)?;
            }
            MacroKind::Assert => {
                let value = values
                    .first()
                    .context(context.error_level, "missing argument for `assert!`")?;
                let value = value.load_value::<bool>()?;
                ensure!(value, context.error_level, "assertion failed");
            }
            MacroKind::AssertEq => {
                let [left, right] = displayed.as_slice() else {
                    crate::bail!(context.error_level, "assert_eq! takes 2 arguments");
                };
                ensure!(
                    left == right,
                    context.error_level,
                    "assertion failed: `(left == right)`\n  left: `{left}`\n right: `{right}`"
                );
            }
        }
        Ok(ExpressionOutput2::unit())
    }

    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        Ok(Self {
            kind: self.kind,
            arguments: self
                .arguments
                .iter()
                .map(|argument| argument.substitute_params(context, span, mapping, error_level))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
