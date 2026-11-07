//! Built-in macro invocations.
//!
//! Only the handful of macros the interpreter implements natively is recognized.
//! Everything else is rejected during analysis: there is no macro expansion, so a
//! call we don't know about can never be executed.

use {
    crate::{
        bail,
        definitions::SubstitutionContext,
        error::{Result, ResultCollector, syntax_error, unsupported},
        scoped,
        type_::Type,
        type_check::{context::AnalysisContext, expression::Expression},
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::{parse::Parser, punctuated::Punctuated},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MacroKind {
    /// `println_old!("{}", value)`
    PrintlnOld,
    /// `assert!(condition)`
    Assert,
    /// `assert_eq!(left, right)`
    AssertEq,
}

#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct MacroExpression {
    pub kind: MacroKind,
    /// Arguments that produce a value, in evaluation order. The format string of
    /// `println_old!` is validated during analysis and is not kept here.
    pub arguments: Vec<Expression>,
    /// The invocation, kept whole: the macro's own body is not an expression tree, and the
    /// diagnostic for one that does not parse re-reads it.
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::Macro>,
    pub span: Span,
}

impl MacroKind {
    pub fn name(self) -> &'static str {
        match self {
            MacroKind::PrintlnOld => "println_old",
            MacroKind::Assert => "assert",
            MacroKind::AssertEq => "assert_eq",
        }
    }
}

impl MacroExpression {
    pub fn new(
        span: &Span,
        syn_repr: &Arc<syn::Macro>,
        arguments: Option<&[scoped::Expr]>,
        context: &mut AnalysisContext<'_>,
    ) -> Result<Self> {
        let kind = if syn_repr.path.is_ident("println_old") {
            MacroKind::PrintlnOld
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

        // The body was parsed when the scoped tree was built, so that the arguments could
        // be given scopes. It only fails to parse here, where the diagnostic is wanted, and
        // re-parsing is what produces it.
        let Some(args) = arguments else {
            let parser = Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
            let err = parser
                .parse2(syn_repr.tokens.clone())
                .expect_err("arguments are unset only when the body does not parse");
            bail!(syntax_error(&err, context.error_level));
        };

        let value_args: Vec<&scoped::Expr> = match kind {
            MacroKind::PrintlnOld => {
                if args.len() != 2 {
                    bail!(unsupported(
                        &**syn_repr,
                        "only `println_old!(\"{}\", x)` form is supported for now",
                        context.error_level
                    ));
                }
                let format_str = match &args[0].kind {
                    scoped::ExprKind::Literal {
                        lit: syn::Lit::Str(s),
                    } => s.value(),
                    _ => bail!(unsupported(
                        &args[0].span,
                        "first argument to `println_old!` must be a string literal",
                        context.error_level,
                    )),
                };
                if format_str != "{}" {
                    bail!(unsupported(
                        &args[0].span,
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
                .map(|arg| Expression::new(arg, context))
                .collect::<Result<_>>()?,
            syn_repr: syn_repr.clone(),
            span: span.clone(),
        })
    }

    pub fn resolve(&mut self, context: &mut AnalysisContext<'_>, self_type: &Type) -> Result<()> {
        let mut results = ResultCollector::new(context.error_level, &self.span);
        for argument in &mut self.arguments {
            results.add(argument.resolve(context));
        }
        match self.kind {
            // `println_old!` accepts anything that can be displayed.
            MacroKind::PrintlnOld => {}
            MacroKind::Assert => {
                if let Some(condition) = self.arguments.first() {
                    results.add(context.equalize_types(
                        &condition.type_,
                        &condition.span,
                        &Type::BOOL,
                        None,
                    ));
                }
            }
            MacroKind::AssertEq => {
                if let [left, right] = self.arguments.as_slice() {
                    results.add(context.equalize_types(
                        &right.type_,
                        &right.span,
                        &left.type_,
                        Some(&left.span),
                    ));
                }
            }
        }
        results.add(context.equalize_types(self_type, &self.span, &Type::UNIT, None));
        results.into()
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            kind: self.kind,
            arguments: self
                .arguments
                .iter()
                .map(|argument| argument.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            syn_repr: self.syn_repr.clone(),
            span: self.span.clone(),
        })
    }
}
