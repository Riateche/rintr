use {
    crate::{
        Context, ErrorLevel, Result, ScopePath, bail,
        definitions::{Bounds, Knowns, Parameters},
        ensure,
        packages::Definitions,
        scoped,
        type_::Type,
        type_check::{
            Binding, Block, BlockOrExpression, FunctionBody, LocalId, SynFn,
            const_::{ConstBody, SynConst},
            context::AnalysisContext,
            expression::Expression,
            local::{Local, LocalInitValue},
            pattern::Pattern,
            statement::Statement,
        },
    },
    derive_more::From,
    itertools::Itertools,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, sync::Arc},
    syn::{Ident, spanned::Spanned},
};

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynFnOrConst {
    Fn(SynFn),
    Const(SynConst),
}

/// A body to analyse: a function's statements, or a const's initializer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ScopedBody {
    Fn(#[serde(with = "serde_rc")] Arc<scoped::Block>),
    Const(#[serde(with = "serde_rc")] Arc<scoped::Expr>),
}

impl SynFnOrConst {
    #[allow(dead_code)]
    pub fn ident(&self) -> Option<&Ident> {
        match self {
            SynFnOrConst::Fn(item) => item.ident(),
            SynFnOrConst::Const(item) => item.ident(),
        }
    }

    pub fn primary_span(&self) -> Cow<'_, Span> {
        match self {
            SynFnOrConst::Fn(item) => item.primary_span(),
            SynFnOrConst::Const(item) => item.primary_span(),
        }
    }

    pub fn as_fn(&self) -> Option<&SynFn> {
        match self {
            SynFnOrConst::Fn(item) => Some(item),
            SynFnOrConst::Const(_) => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisInput {
    pub syn_repr: SynFnOrConst,
    /// The body, as built by scope initialization and carried here by the item it belongs to.
    pub body: ScopedBody,
    pub params: Parameters,
    pub impl_or_trait_params: Option<Parameters>,
    pub knowns: Knowns,
    pub type_: Type,
    // fn scope for fn, parent scope for const
    pub scope_path: ScopePath,
}

#[derive(Debug, Clone, From)]
pub enum FunctionOrConstBody {
    Function(FunctionBody),
    Const(ConstBody),
}

/// A body is analysed as it was declared, with none of its generic parameters set.
pub(super) fn ensure_not_instantiated(input: &AnalysisInput) -> Result<()> {
    if !input.params.current_mapping().is_empty() {
        bail!(
            ErrorLevel::Detailed,
            "function or const is already instantiated"
        );
    }
    if let Some(impl_generics) = &input.impl_or_trait_params {
        if !impl_generics.current_mapping().is_empty() {
            bail!(
                ErrorLevel::Detailed,
                "function or const is already instantiated"
            );
        }
    }
    Ok(())
}

/// The parameters of the function being analysed (a const has none of its own) and of the
/// trait or `impl` block it belongs to, if any, with the bounds of both.
///
/// These are the parameters that are fixed while the body is analysed, and the ones a
/// desugared closure struct is generic over.
pub(super) fn all_params(input: &AnalysisInput) -> Parameters {
    let mut all_bounds = input
        .impl_or_trait_params
        .as_ref()
        .map_or_else(Bounds::empty, |params| params.bounds().clone());
    all_bounds.append(input.params.bounds());
    Parameters::new_without_defaults(
        input
            .impl_or_trait_params
            .as_ref()
            .into_iter()
            .flat_map(|g| g.params())
            .chain(input.params.params())
            .cloned()
            .collect_vec(),
        all_bounds,
    )
}

/// Build the typed tree of a body, with nothing in it inferred yet: names are resolved,
/// locals are created, and `?` and `for` are desugared.
///
/// A function's arguments become `let` statements at the start of its block.
pub(super) fn build_body(
    input: &AnalysisInput,
    context: &mut AnalysisContext<'_>,
) -> Result<BlockOrExpression> {
    let mut arg_locals = Vec::new();
    if let SynFnOrConst::Fn(syn_repr) = &input.syn_repr {
        let fn_type = input
            .type_
            .as_fn()
            .context(ErrorLevel::Detailed, "function type must be fn")?;
        let signature = syn_repr.signature().context(
            ErrorLevel::Detailed,
            "cannot resolve closure outside of its owning body",
        )?;
        ensure!(
            signature.inputs.len() == fn_type.arguments().len(),
            ErrorLevel::Detailed,
            "argument count mismatch in signature"
        );

        for (pos, (input, type_)) in signature.inputs.iter().zip(fn_type.arguments()).enumerate() {
            match input {
                syn::FnArg::Receiver(receiver) => {
                    let self_ident = Ident::new("self", receiver.self_token.span.clone());
                    let self_local_id = LocalId::new(self_ident.clone());
                    context
                        .binding_frames
                        .last_mut()?
                        .add_binding(Binding::new(self_local_id.clone()));
                    context.locals.insert(self_local_id.clone(), type_.clone());
                    arg_locals.push(create_self_local(
                        context.definitions,
                        self_ident,
                        self_local_id,
                        type_.clone(),
                        receiver.span().into_owned(),
                    ));
                }
                syn::FnArg::Typed(pat_type) => {
                    let local = Local {
                        pattern: Pattern::new((*pat_type.pat).clone(), context)?,
                        type_ascription: Some(type_.clone()),
                        type_ascription_span: None,
                        init_value: Some(LocalInitValue::Argument(pos)),
                        diverge: None,
                        is_super: false,
                        span: pat_type.span().into_owned(),
                    };
                    arg_locals.push(local);
                }
            }
        }
    }

    // The body was built by scope initialization, with the scope of every construct inside
    // it already attached.
    Ok(match &input.body {
        ScopedBody::Fn(body) => {
            let mut block = Block::new(body, context)?;
            block.statements = arg_locals
                .into_iter()
                .map(Box::new)
                .map(Statement::Local)
                .chain(block.statements)
                .collect();
            block.into()
        }
        ScopedBody::Const(body) => Expression::new(body, context)?.into(),
    })
}

pub fn create_self_local(
    definitions: Definitions<'_>,
    self_ident: Ident,
    self_local_id: LocalId,
    self_arg_type: Type,
    span: Span,
) -> Local {
    // `self` is an argument like any other. Giving it a local of its own
    // is what lets the body reach the receiver value by position; the
    // binding above only exists to resolve names during analysis.
    // `receiver.mutability` is the `mut` of `&mut self`, which the
    // type already carries — it does not make the binding mutable.
    create_argument_local(
        definitions,
        self_ident,
        self_local_id,
        self_arg_type,
        0,
        span,
    )
}

/// A `Local` binding the argument at `position` to a plain, immutable `local_id`.
pub fn create_argument_local(
    definitions: Definitions<'_>,
    ident: Ident,
    local_id: LocalId,
    type_: Type,
    position: usize,
    span: Span,
) -> Local {
    let syn_pattern = syn::PatIdent {
        attrs: Vec::new(),
        by_ref: None,
        mutability: None,
        ident,
        subpat: None,
    };
    Local {
        pattern: Pattern::new_binding(local_id, type_.clone(), syn_pattern, definitions),
        type_ascription: Some(type_),
        type_ascription_span: None,
        init_value: Some(LocalInitValue::Argument(position)),
        diverge: None,
        is_super: false,
        span,
    }
}
