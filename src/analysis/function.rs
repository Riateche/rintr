use {
    crate::{
        ScopePath,
        analysis::{Block, Local, LocalBindingIdent, LocalInitValue, Statement, pattern::Pattern},
        bail,
        binding::{Binding, BindingFrameKind, BindingFrames},
        context::InterpreterContext,
        definitions::{TypeParameter, TypeParameters},
        ensure,
        error::{Context, Error, ErrorDetail, ErrorId, ErrorLevel, Result, ResultCollector},
        executor::syn_type_to_type_with_binding_frames,
        name_resolver::PathContext,
        scope_path::ScopePathComponent,
        type_::{FnType, Type, UnknownType},
        value::ValueBox,
    },
    derive_more::From,
    indexmap::IndexMap,
    itertools::{EitherOrBoth, Itertools},
    proc_macro2::{Ident, Span},
    serde::{Deserialize, Serialize},
    std::{borrow::Cow, iter::once, mem, sync::Arc},
    syn::spanned::Spanned,
};

const MAX_STRENGTH: u32 = 3;

pub struct FunctionAnalysisContext<'a> {
    pub interpreter: &'a InterpreterContext,
    pub syn_repr: &'a SynFn,
    pub fn_type: &'a FnType,
    pub known_params: &'a [TypeParameter],
    pub binding_frames: &'a mut BindingFrames,
    /// ```text
    /// ≥1 - infer left side of binary / base of unary based on return type;
    /// ≥1 - infer right side of binary based on trait impls;
    /// ≥1 - if condition;
    /// <2 - promote errors ignored, ≥2 - promote errors returned;
    /// 3 (max) - numeric type fallback.
    /// ```
    pub strength: u32,
    pub had_progress: &'a mut bool,
    pub next_unknown_type_id: &'a mut u64,
    pub current_type_substitutions: &'a mut IndexMap<Type, Type>,
    pub new_type_substitutions: &'a mut IndexMap<Type, Type>,
    pub details: &'a mut Vec<ErrorDetail>,
    pub locals: &'a mut IndexMap<LocalBindingIdent, Type>,
    pub pop_frame_on_drop: bool,
    pub ensure_full_resolution: bool,
    pub error_level: ErrorLevel,

    pub scope_path: ScopePath,
}

impl<'a> FunctionAnalysisContext<'a> {
    pub fn reborrow(&mut self) -> FunctionAnalysisContext<'_> {
        FunctionAnalysisContext {
            interpreter: self.interpreter,
            syn_repr: self.syn_repr,
            fn_type: self.fn_type,
            binding_frames: self.binding_frames,
            known_params: self.known_params,
            strength: self.strength,
            current_type_substitutions: self.current_type_substitutions,
            new_type_substitutions: self.new_type_substitutions,
            details: self.details,
            locals: self.locals,
            had_progress: self.had_progress,
            next_unknown_type_id: self.next_unknown_type_id,
            scope_path: self.scope_path.clone(),
            pop_frame_on_drop: false,
            ensure_full_resolution: false,
            error_level: self.error_level,
        }
    }

    pub fn create_unknown_type(&mut self) -> UnknownType {
        let value = UnknownType::new(*self.next_unknown_type_id);
        *self.next_unknown_type_id += 1;
        value
    }

    pub fn parse_type(&self, type_: &syn::Type) -> Result<Type> {
        syn_type_to_type_with_binding_frames(
            self.interpreter,
            &self.scope_path,
            type_,
            Some(self.binding_frames),
            PathContext::Expression,
            self.error_level,
        )
    }

    pub fn local_type(&mut self, ident: &LocalBindingIdent) -> Result<Type> {
        self.locals
            .get(ident)
            .cloned()
            .context(ErrorLevel::Detailed, "unknown local ident")
    }

    pub fn equalize_types(
        &mut self,
        type1: &Type,
        span1: &Span,
        type2: &Type,
        span2: Option<&Span>,
    ) -> Result<()> {
        if self.ensure_full_resolution {
            let types_spans = [(type1, span1), (type2, span2.unwrap_or(span1))];
            for (type_, span) in types_spans {
                if type_.has_unknowns(self.known_params) {
                    let message = if type_.is_unknown() || type_.is_generic_parameter() {
                        "cannot infer type of this expression".to_owned()
                    } else {
                        format!("cannot fully infer type `{type_}`")
                    };
                    bail!(Error::new(
                        ErrorId::CannotInferType,
                        span,
                        message,
                        "unknown type",
                        self.error_level
                    ));
                }
            }
        }

        if type1 == type2 {
            return Ok(());
        }

        let (substitutions, more_narrow, _more_narrow_span, _less_narrow, less_narrow_span) =
            if let Some(substitutions) = type_substitutions(type1, type2) {
                (substitutions, type1, Some(span1), type2, span2)
            } else if let Some(substitutions) = type_substitutions(type2, type1) {
                (substitutions, type2, span2, type1, Some(span1))
            } else {
                let mut err = Error::new(
                    ErrorId::TypeMismatch,
                    span1,
                    format!("type mismatch: expected `{}`, provided `{}`", type2, type1),
                    "type mismatch",
                    self.error_level,
                );
                if let Some(span2) = span2 {
                    err =
                        err.with_detail(span2, format!("expected type `{}` based on this", type2));
                }
                const EXTRA_DETAILS: bool = false;
                if EXTRA_DETAILS {
                    err.add_details(self.details);
                }
                bail!(err);
            };

        // These details are only ever attached to an error that gets shown, so there is
        // nothing to collect when we're not generating one.
        if !more_narrow.is_unknown() && self.error_level != ErrorLevel::Minimal {
            let span = less_narrow_span.unwrap_or(span1);
            let message = format!("inferred type `{}` here", more_narrow);
            if !self.details.iter().any(|d| {
                d.message() == message
                    && d.span()
                        .is_some_and(|s| s.byte_range() == span.byte_range())
            }) {
                self.details.push(ErrorDetail::new(
                    ErrorId::TypeMismatch,
                    span,
                    message,
                    None,
                    self.error_level,
                ));
            }
        }
        tracing::trace!(
            "added substitutions: {substitutions:?} from \n{}",
            std::backtrace::Backtrace::capture()
        );
        self.new_type_substitutions.extend(substitutions);
        Ok(())
    }

    pub fn enter_scope(&mut self, component: ScopePathComponent) -> FunctionAnalysisContext<'_> {
        let new_scope_path = self.scope_path.join(component);
        self.binding_frames
            .push_frame(BindingFrameKind::Block, new_scope_path.clone());
        let mut scope = self.reborrow();
        scope.scope_path = new_scope_path;
        scope.pop_frame_on_drop = true;
        scope
    }

    pub fn insert_unknowns_mapping(&mut self, params: &TypeParameters) -> IndexMap<Type, Type> {
        params
            .params()
            .iter()
            .zip(params.values())
            .filter(|(a, b)| Some(*a) == b.as_generic_parameter())
            .map(|(a, _)| (a.clone().into(), self.create_unknown_type().into()))
            .collect()
    }
}

impl Drop for FunctionAnalysisContext<'_> {
    fn drop(&mut self) {
        if self.pop_frame_on_drop {
            if self.binding_frames.pop_frame().is_err() {
                eprintln!("binding_frames.pop_frame() failed in FunctionAnalysisContext::drop");
                std::process::exit(1);
            }
        }
    }
}

fn type_substitutions_multi<'a>(
    iter1: impl IntoIterator<Item = &'a Type>,
    iter2: impl IntoIterator<Item = &'a Type>,
) -> Option<Vec<(Type, Type)>> {
    let mut output = Vec::new();
    let mut any_more_known = false;
    for item in iter1.into_iter().zip_longest(iter2) {
        let EitherOrBoth::Both(item1, item2) = item else {
            // iter length mismatch
            return None;
        };
        if item1 != item2 {
            if let Some(substitutions) = type_substitutions(item1, item2) {
                output.extend(substitutions);
                any_more_known = true;
            } else if let Some(substitutions) = type_substitutions(item2, item1) {
                output.extend(substitutions);
                any_more_known = true;
            } else {
                // incompatible type
                return None;
            }
        }
    }
    if any_more_known { Some(output) } else { None }
}

// type1 is assumed to be more narrow than type2
fn type_substitutions(type1: &Type, type2: &Type) -> Option<Vec<(Type, Type)>> {
    if type2.is_unknown() {
        // This is fine even if type1 is also unknown.
        return Some(vec![(type2.clone(), type1.clone())]);
    }
    if !type1.is_never() && !type1.is_unknown() && type2.is_never() {
        // Never can coerce to any other type.
        return Some(vec![]);
    }

    match (type1, type2) {
        (Type::Numeric(inner_type1), Type::Numeric(inner_type2)) => {
            if ((inner_type1.is_known_integer() || inner_type1.is_unknown_integer())
                && inner_type2.is_unknown_integer())
                || ((inner_type1.is_known_float() || inner_type1.is_unknown_float())
                    && inner_type2.is_unknown_float())
            {
                Some(vec![(type2.clone(), type1.clone())])
            } else {
                None
            }
        }
        (Type::Slice { item: item1 }, Type::Slice { item: item2 }) => {
            type_substitutions(item1, item2)
        }
        (Type::Tuple(type1), Type::Tuple(type2)) => {
            type_substitutions_multi(type1.fields(), type2.fields())
        }
        (Type::Enum(type1), Type::Enum(type2)) => {
            type_substitutions_multi(type1.generics(), type2.generics())
        }
        (Type::Struct(type1), Type::Struct(type2)) => {
            type_substitutions_multi(type1.generics(), type2.generics())
        }
        (Type::Fn(type1), Type::Fn(type2)) => type_substitutions_multi(
            once(type1.return_type()).chain(type1.arguments()),
            once(type2.return_type()).chain(type2.arguments()),
        ),
        (Type::Ref { target: target1 }, Type::Ref { target: target2 }) => {
            type_substitutions(target1, target2)
        }
        (Type::RefMut { target: target1 }, Type::RefMut { target: target2 }) => {
            type_substitutions(target1, target2)
        }
        (Type::DeferredDeref { target: target1 }, Type::DeferredDeref { target: target2 }) => {
            type_substitutions(target1, target2)
        }
        (Type::AssociatedType(type1), Type::AssociatedType(type2)) => {
            if type1.ident() == type2.ident()
                && type1.trait_().trait_ == type1.trait_().trait_
                && let Some(substitutions) = type_substitutions_multi(
                    once(type1.self_type()).chain(type1.trait_().arguments()),
                    once(type2.self_type()).chain(type2.trait_().arguments()),
                )
            {
                Some(substitutions)
            } else {
                // They could be the same, but we don't have enough information yet.
                Some(Vec::new())
            }
        }
        // They could be the same, but we don't have enough information yet.
        (Type::AssociatedType(_), _) | (_, Type::AssociatedType(_)) => Some(Vec::new()),
        (Type::Unknown(_), Type::Never) => Some(vec![(type1.clone(), type2.clone())]),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionAnalysisInput {
    #[serde(with = "serde_rc")]
    pub syn_repr: Arc<SynFn>,
    pub generics: TypeParameters,
    pub impl_or_trait_generics: Option<TypeParameters>,
    pub fn_type: FnType,
    pub fn_scope_path: ScopePath,
}

pub fn resolve_function(
    context: &InterpreterContext,
    input: &FunctionAnalysisInput,
) -> Result<FunctionBody> {
    tracing::trace!("analysing `{}`", input.fn_scope_path);
    let mut had_progress = false;
    let mut next_unknown_type_id = 1;
    let mut binding_frames = BindingFrames::new();
    let frame = binding_frames.push_frame(BindingFrameKind::Function, input.fn_scope_path.clone());
    if input.generics.current_mapping().next().is_some() {
        // not analysing already instantiated function
        bail!(ErrorLevel::Detailed, "function is already instantiated");
    }
    frame.add_bounds(input.generics.bounds());
    if let Some(impl_generics) = &input.impl_or_trait_generics {
        if impl_generics.current_mapping().next().is_some() {
            // not analysing already instantiated function
            bail!(ErrorLevel::Detailed, "function is already instantiated");
        }
        frame.add_bounds(impl_generics.bounds());
    }
    let mut current_type_substitutions = IndexMap::new();
    let mut new_type_substitutions = IndexMap::new();
    let mut locals = IndexMap::new();
    let mut details = Vec::new();
    let known_params = input
        .impl_or_trait_generics
        .as_ref()
        .into_iter()
        .flat_map(|g| g.params())
        .chain(input.generics.params())
        .cloned()
        .collect_vec();

    let mut context = FunctionAnalysisContext {
        interpreter: context,
        syn_repr: &input.syn_repr,
        fn_type: &input.fn_type,
        binding_frames: &mut binding_frames,
        known_params: &known_params,
        strength: 0,
        pop_frame_on_drop: true,
        ensure_full_resolution: false,
        current_type_substitutions: &mut current_type_substitutions,
        new_type_substitutions: &mut new_type_substitutions,
        details: &mut details,
        locals: &mut locals,
        scope_path: input.fn_scope_path.clone(),
        had_progress: &mut had_progress,
        next_unknown_type_id: &mut next_unknown_type_id,
        // Building the expression tree below happens once and its errors are reported
        // directly, so it needs full detail. The resolution loop lowers this to
        // `Minimal` for its iterations.
        error_level: ErrorLevel::Detailed,
    };

    let Some(block) = input.syn_repr.block() else {
        bail!(ErrorLevel::Detailed, "invalid function kind");
    };

    let signature = input.syn_repr.signature();
    ensure!(
        signature.inputs.len() == input.fn_type.arguments().len(),
        ErrorLevel::Detailed,
        "argument count mismatch in signature"
    );

    let mut arg_locals = Vec::new();
    for (pos, (input, type_)) in signature
        .inputs
        .iter()
        .zip(input.fn_type.arguments())
        .enumerate()
    {
        match input {
            syn::FnArg::Receiver(receiver) => {
                let self_binding =
                    LocalBindingIdent::new(Ident::new("self", receiver.self_token.span.clone()));
                context
                    .binding_frames
                    .last_mut()?
                    .add_binding(Binding::new(self_binding.clone(), ValueBox::unit()));
                context.locals.insert(self_binding, type_.clone());
            }
            syn::FnArg::Typed(pat_type) => {
                let local = Local {
                    pattern: Pattern::new((*pat_type.pat).clone(), &mut context)?,
                    type_ascription: Some(type_.clone()),
                    init_value: Some(LocalInitValue::Argument(pos)),
                    diverge: None,
                    syn_repr: pat_type.clone().into(),
                };
                arg_locals.push(local);
            }
        }
    }
    let mut block = Block::new(block.clone(), &mut context)?;
    block.statements = arg_locals
        .into_iter()
        .map(Box::new)
        .map(Statement::Local)
        .chain(block.statements)
        .collect();

    loop {
        *context.had_progress = false;

        // Failures are expected while iterating towards a fixpoint, and all but the last
        // one are discarded, so don't pay for messages we'll never show.
        context.error_level = ErrorLevel::Minimal;
        let result = resolve_locals_and_block(&mut block, &mut context);

        if result.is_ok() {
            context.current_type_substitutions.clear();
            if !context.new_type_substitutions.is_empty() {
                *context.had_progress = true;
                tracing::trace!("result: {result:?}");
                tracing::trace!("-------------------\nblock: {block:#?}");
                tracing::trace!(
                    "new_type_substitutions: {:?}",
                    context.new_type_substitutions
                );
            }
            mem::swap(
                context.current_type_substitutions,
                context.new_type_substitutions,
            );
        } else {
            context
                .current_type_substitutions
                .extend(context.new_type_substitutions.drain(..));
        }

        if *context.had_progress {
            context.strength = 0;
        } else if context.strength == MAX_STRENGTH {
            context.ensure_full_resolution = true;
            // This error is the one that gets reported, so resolve once more to
            // collect the diagnostics we skipped above. Substitutions are only
            // updated on success, so the state is exactly what it was for the failed
            // run and this must fail the same way.
            context.error_level = ErrorLevel::Detailed;
            resolve_locals_and_block(&mut block, &mut context)?;
            break;
        } else {
            context.strength += 1;
        }
    }

    drop(context);
    binding_frames.close()?;

    tracing::trace!("resolved: {block:#?}");

    Ok(FunctionBody {
        locals,
        block,
        syn_repr: input.syn_repr.clone(),
    })
}

fn resolve_locals_and_block(
    block: &mut Block,
    context: &mut FunctionAnalysisContext<'_>,
) -> Result<()> {
    let mut results = ResultCollector::new(context.error_level, context.syn_repr.ident());
    for (ident, local) in &mut *context.locals {
        if let Some(new_local) = results.add_value(local.substitute_params(
            context.interpreter,
            &ident.0.span(),
            context.current_type_substitutions,
            ErrorLevel::Detailed,
        )) {
            *local = new_local;
        }
    }
    results.add(block.resolve(
        context,
        Some((
            context.fn_type.return_type(),
            &context.syn_repr.return_type_span(),
        )),
    ));
    results.into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionBody {
    pub locals: IndexMap<LocalBindingIdent, Type>,
    pub block: Block,
    #[serde(with = "serde_rc")]
    pub syn_repr: Arc<SynFn>,
}

#[derive(Debug, Clone, From, Serialize, Deserialize)]
pub enum SynFn {
    Regular(syn::ItemFn),
    Associated(syn::ImplItemFn),
    TraitDefault(syn::TraitItemFn),
}

impl SynFn {
    pub fn signature(&self) -> &syn::Signature {
        match self {
            SynFn::Regular(item) => &item.sig,
            SynFn::Associated(item) => &item.sig,
            SynFn::TraitDefault(item) => &item.sig,
        }
    }

    pub fn return_type_span(&self) -> Cow<'_, Span> {
        let sig = self.signature();
        match &sig.output {
            syn::ReturnType::Default => Cow::Borrowed(sig.ident.span()),
            syn::ReturnType::Type(_, type_) => type_.span(),
        }
    }

    pub fn block(&self) -> Option<&syn::Block> {
        match self {
            SynFn::Regular(item) => Some(&item.block),
            SynFn::Associated(item) => Some(&item.block),
            SynFn::TraitDefault(item) => item.default.as_ref(),
        }
    }

    pub fn ident(&self) -> &Ident {
        &self.signature().ident
    }
}

impl FunctionBody {
    pub fn substitute_params(
        &self,
        context: &InterpreterContext,
        span: &Span,
        mapping: &IndexMap<Type, Type>,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let mut new_locals = IndexMap::new();
        for (ident, type_) in &self.locals {
            new_locals.insert(
                ident.clone(),
                type_.substitute_params(context, span, mapping, error_level)?,
            );
        }
        Ok(Self {
            locals: new_locals,
            block: self
                .block
                .substitute_params(context, span, mapping, error_level)?,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
