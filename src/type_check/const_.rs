use {
    super::resolver::AnalysisInput,
    crate::{
        ErrorLevel, Result, ScopePath, bail,
        definitions::{Knowns, ParameterValue, Parameters},
        error::{Error, ErrorId},
        packages::Definitions,
        scoped,
        type_::Type,
        type_check::{
            LocalId,
            check::check_function_or_const,
            expression::{Expression, ExpressionKind},
            resolver::{FunctionOrConstBody, ScopedBody},
            visit::{Node, visit},
        },
    },
    derive_more::From,
    indexmap::IndexMap,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, sync::Arc},
    syn::{Ident, spanned::Spanned},
};

/// A const body with every path resolved and every expression typed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstBody {
    /// The const, static or const expression this is the body of.
    scope_path: ScopePath,
    locals: IndexMap<LocalId, Type>,
    expression: Expression,
    knowns: Knowns,
    syn_repr: SynConst,
}

impl ConstBody {
    pub fn new(
        scope_path: ScopePath,
        locals: IndexMap<LocalId, Type>,
        expression: Expression,
        knowns: Knowns,
        syn_repr: SynConst,
    ) -> Self {
        Self {
            scope_path,
            locals,
            expression,
            knowns,
            syn_repr,
        }
    }

    pub fn parse(context: Definitions<'_>, input: &ConstAnalysisInput) -> Result<ConstBody> {
        let output = check_function_or_const(
            context,
            &AnalysisInput {
                syn_repr: input.syn_repr.clone().into(),
                body: ScopedBody::Const(input.body.clone()),
                params: Parameters::empty(),
                impl_or_trait_params: input.impl_or_trait_params.clone(),
                type_: input.type_.clone(),
                scope_path: input.parent_scope_path.clone(),
                knowns: input.knowns.clone(),
            },
        )?;
        let FunctionOrConstBody::Const(output) = output else {
            bail!(ErrorLevel::Detailed, "expected const");
        };
        Ok(output)
    }

    pub fn scope_path(&self) -> &ScopePath {
        &self.scope_path
    }

    pub(super) fn locals(&self) -> &IndexMap<LocalId, Type> {
        &self.locals
    }

    pub(super) fn expression(&self) -> &Expression {
        &self.expression
    }

    pub fn syn_repr(&self) -> &SynConst {
        &self.syn_repr
    }

    pub fn knowns(&self) -> &Knowns {
        &self.knowns
    }

    /// Reject a generic parameter used in this const's expression.
    ///
    /// Rust forbids one in an anonymous const operation, and this interpreter could not
    /// evaluate one either: a parameter has no value until a use site substitutes it, while
    /// an anonymous const is evaluated where it is written. Without this the body analyzes
    /// and lowers, then fails at execution with
    /// [`ConstParameterValue::store`](crate::definitions::ConstParameterValue::store)'s
    /// internal message.
    ///
    /// A parameter shows up in one of three places: as a const parameter read directly
    /// (`N + 1`), as a type argument of something called (`size_of::<T>()`, whose own type is
    /// a plain `usize`), or in the type of any expression along the way.
    pub fn ensure_no_generic_params(&self, error_level: ErrorLevel) -> Result<()> {
        visit(Node::Expression(&self.expression), &mut |node| {
            let Node::Expression(expression) = node else {
                return Ok(());
            };
            let offender_span = match &expression.kind {
                ExpressionKind::ConstParameter(expression) => Some(&expression.span),
                ExpressionKind::FunctionPointer(expression) => expression
                    .definition
                    .params()
                    .values()
                    .iter()
                    .any(parameter_value_is_generic)
                    .then_some(&expression.span),
                _ if expression.type_.has_real_params_or_associated_types() => {
                    Some(&expression.span)
                }
                _ => None,
            };
            if let Some(span) = offender_span {
                bail!(Error::new(
                    ErrorId::GenericParamInConstOperation,
                    span,
                    "generic parameters may not be used in const operations",
                    "not allowed",
                    error_level,
                ))
            } else {
                Ok(())
            }
        })
    }
}

/// Whether `value` still names a generic parameter, rather than standing for a concrete one.
///
/// Narrower than [`ParameterValue::has_params`](crate::definitions::ParameterValue::has_params),
/// which also counts an inference placeholder: analysis has finished by the time this runs, so
/// a placeholder left over is not a generic parameter.
fn parameter_value_is_generic(value: &ParameterValue) -> bool {
    match value {
        ParameterValue::Type(type_) => type_.has_real_params_or_associated_types(),
        ParameterValue::Const(value) => value.is_param(),
        ParameterValue::Region(_) => false,
    }
}

#[derive(derive_more::Debug, Clone, From, Serialize, Deserialize)]
pub enum SynConst {
    Regular(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ItemConst>,
    ),
    Impl(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ImplItemConst>,
    ),
    Trait(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::TraitItemConst>,
    ),
    /// The initializer of a `static`. A static is not a const, but its initializer is
    /// analyzed and evaluated exactly like one.
    Static(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::ItemStatic>,
    ),
    /// Discriminant of an enum variant (`Variant = expr`). It is not a `const` item, but
    /// it is analyzed and evaluated exactly like one.
    Discriminant(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::Variant>,
    ),
    /// An anonymous const operation: an array length or a const generic argument. Not an
    /// item, and with no name of its own, but analyzed and evaluated exactly like a const.
    Anonymous(
        #[serde(with = "serde_rc")]
        #[debug(skip)]
        Arc<syn::Expr>,
    ),
    /// A const lowering made up for a value that has to outlive the body it is written in:
    /// a promoted constant, or a temporary a const or static initializer extends. Its body
    /// is an expression of that body, so there is no syntax of its own to keep -- only where
    /// it was written.
    Generated(Span),
}

impl SynConst {
    pub fn ident(&self) -> Option<&Ident> {
        match self {
            SynConst::Regular(item) => Some(&item.ident),
            SynConst::Impl(item) => Some(&item.ident),
            SynConst::Trait(item) => Some(&item.ident),
            SynConst::Static(item) => Some(&item.ident),
            SynConst::Discriminant(item) => Some(&item.ident),
            SynConst::Anonymous(_) | SynConst::Generated(_) => None,
        }
    }

    /// The span a diagnostic about this const as a whole points at.
    ///
    /// Its name, or the expression itself for the one kind of const that has no name.
    pub fn primary_span(&self) -> Cow<'_, Span> {
        match self {
            SynConst::Regular(item) => Cow::Borrowed(item.ident.span()),
            SynConst::Impl(item) => Cow::Borrowed(item.ident.span()),
            SynConst::Trait(item) => Cow::Borrowed(item.ident.span()),
            SynConst::Static(item) => Cow::Borrowed(item.ident.span()),
            SynConst::Discriminant(item) => Cow::Borrowed(item.ident.span()),
            SynConst::Anonymous(expr) => expr.span(),
            SynConst::Generated(span) => Cow::Borrowed(span),
        }
    }
}

/// Everything the analysis of one const needs to know about it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstAnalysisInput {
    syn_repr: SynConst,
    /// The initializer, as built by scope initialization.
    #[serde(with = "serde_rc")]
    body: Arc<scoped::Expr>,
    /// The enclosing `impl`'s or trait's parameters as declared, never substituted: the
    /// body is analysed once, generically, and each use site substitutes into the result.
    impl_or_trait_params: Option<Parameters>,
    /// The bounds as declared, for the same reason.
    knowns: Knowns,
    type_: Type,
    parent_scope_path: ScopePath,
}

impl ConstAnalysisInput {
    pub fn new(
        syn_repr: SynConst,
        body: Arc<scoped::Expr>,
        impl_or_trait_params: Option<Parameters>,
        knowns: Knowns,
        type_: Type,
        parent_scope_path: ScopePath,
    ) -> Self {
        Self {
            syn_repr,
            body,
            impl_or_trait_params,
            knowns,
            type_,
            parent_scope_path,
        }
    }
}
