use {
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result, ScopePath, bail,
        definitions::{
            ConstParameterValue, Knowns, ParamMapping, ParameterValue, Parameters,
            SubstitutionContext, UnknownConstParamValue,
        },
        error::ErrorDetail,
        packages::Definitions,
        path_resolver::{PathContext, ResolutionContext},
        scope::{UnnamedScopeId, UnnamedScopeKind},
        scope_path::ScopePathComponent,
        scoped::ClosureSpans,
        type_::{ClosureType, Type, UnknownType, syn_type_to_type},
        type_check::{
            Binding, BindingFrameKind, BindingFrames, LocalId,
            expression::{Expression, coerce_deref, coerce_pointer, coerce_unsize_to_dyn},
            insert_unknowns_mapping,
            label::Label,
            resolver::SynFnOrConst,
        },
    },
    indexmap::IndexMap,
    itertools::{EitherOrBoth, Itertools},
    proc_macro2::Span,
    std::{iter::once, sync::Arc},
    syn::{Ident, Token},
};

#[derive(Debug)]
pub struct UnknownFactory {
    next_unknown_id: u64,
}

impl UnknownFactory {
    pub fn new() -> Self {
        Self { next_unknown_id: 1 }
    }

    pub fn create_unknown_type(&mut self) -> UnknownType {
        let value = UnknownType::new(self.next_unknown_id);
        self.next_unknown_id += 1;
        value
    }

    pub fn create_unknown_const(&mut self) -> UnknownConstParamValue {
        let value = UnknownConstParamValue::new(self.next_unknown_id);
        self.next_unknown_id += 1;
        value
    }
}

pub const MAX_STRENGTH: u32 = 4;

/// A node that can be targeted by a `break`: a `loop` or a labeled block.
///
/// Analysis keeps a stack of these because such a construct only ever sees the type of its
/// body's tail expression, and a `break` is the other way it produces a value. The stack
/// the lowering keeps is for jump destinations, which is a separate question: a `break`
/// that reaches nothing at all is reported there, not here.
pub struct BreakTarget {
    pub label: Option<Label>,
    /// The type a `break` leaving this construct has to produce, or `None` when it cannot
    /// carry a value at all: a `while` or `for` loop has nothing to hand one to.
    pub break_type: Option<Type>,
    /// Whether this is a labeled block rather than a loop. A `break` or `continue`
    /// with no label cannot leave a labeled block. A labeled `continue` cannot target it.
    pub is_labeled_block: bool,
}

impl BreakTarget {
    /// A `loop`: `break x` is the only way it produces a value, so that value is the type
    /// of the loop expression.
    pub fn loop_(label: Option<Label>, type_: Type) -> Self {
        Self {
            label,
            break_type: Some(type_),
            is_labeled_block: false,
        }
    }

    /// A `while` or `for` loop: it always produces `()`, so a `break` leaving it carries
    /// nothing.
    pub fn unit_loop(label: Option<Label>) -> Self {
        Self {
            label,
            break_type: None,
            is_labeled_block: false,
        }
    }

    /// A labeled block: `break 'a x` is the other way it produces its value, next to its
    /// tail expression, so the two have the same type.
    pub fn labeled_block(label: Label, type_: Type) -> Self {
        Self {
            label: Some(label),
            break_type: Some(type_),
            is_labeled_block: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Closure {
    pub type_: ClosureType,
    pub arguments: Vec<Type>,
    pub return_type: Type,
    pub move_: Option<Token![move]>,
    // TODO: receiver_type (Fn, FnMut, FnOnce), captures and their types
    pub spans: Arc<ClosureSpans>,
}

impl Closure {
    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            type_: self.type_.substitute_params(context)?,
            arguments: self
                .arguments
                .iter()
                .map(|arg| arg.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            return_type: self.return_type.substitute_params(context)?,
            move_: self.move_.clone(),
            spans: self.spans.clone(),
        })
    }
}

pub struct AnalysisContext<'a> {
    pub definitions: Definitions<'a>,
    pub syn_repr: &'a SynFnOrConst,
    pub type_: &'a Type,
    /// Parameters of the current function (unless we're analyzing a const)
    /// and parameters of the owning trait or impl block (if any).
    pub all_params: &'a Parameters,
    /// Information from bounds declared on the function or const being analysed
    /// and on the `impl` block or trait it belongs to.
    pub knowns: &'a Knowns,
    pub binding_frames: &'a mut BindingFrames,
    /// The return type of the current closure (if any). Used for handling `return` expressions.
    pub closure_return_type: Option<Type>,
    /// The loops and labeled blocks enclosing the expression being analysed, innermost
    /// last.
    pub break_targets: &'a mut Vec<BreakTarget>,
    /// How much of `break_targets` the expression being analysed can reach.
    ///
    /// A closure body cannot leave the closure, so the loops around the closure are not
    /// targets for a `break` inside it. They stay on the stack because the expressions after
    /// the closure can still reach them.
    pub break_target_min_index: usize,
    /// ```text
    /// ≥1 - infer left side of binary / base of unary based on return type;
    /// ≥1 - infer right side of binary based on trait impls;
    /// ≥1 - if condition;
    /// <2 - promote errors ignored, ≥2 - promote errors returned;
    /// 3 - numeric type fallback, except where an operator may still constrain the
    ///     literal (see `defer_numeric_fallback`);
    /// 4 (max) - lets promotion see the types the fallback settled on. Promotion reads
    ///     operand types recorded by the previous pass, so `1 == 2` and `2.ne(x)` can
    ///     only resolve an iteration after the fallback ran.
    /// ```
    pub strength: u32,
    /// A flag indicating that type check has advanced. It's set automatically when
    /// `equalize_types` produces a new type mapping, but needs to be set explicitly
    /// after other transformations, such as successful resolution of a method or cast,
    /// or successful promotion of an expression to another expression.
    pub had_progress: &'a mut bool,
    /// Set while resolving the right operand of a binary operator whose left operand's
    /// type is not known yet.
    ///
    /// The numeric fallback commits to a type,
    /// so a literal the enclosing operator is still about to constrain must not take it.
    /// For example, in `x << 1 | 1` the shift's own type is only known once its amount has defaulted
    /// to `i32`; defaulting the `| 1` in that same pass would ask for `usize: BitOr<i32>`
    /// instead of letting the impl lookup settle it on `usize` a pass later.
    pub defer_numeric_fallback: bool,
    pub unknown_factory: &'a mut UnknownFactory,
    pub current_type_substitutions: &'a mut ParamMapping,
    pub new_type_substitutions: &'a mut ParamMapping,
    pub details: &'a mut Vec<ErrorDetail>,
    pub locals: &'a mut IndexMap<LocalId, Type>,
    pub closures: &'a mut IndexMap<ScopePath, Closure>,
    pub pop_frame_on_drop: bool,
    pub pop_break_target_on_drop: bool,
    pub ensure_full_resolution: bool,
    pub error_level: ErrorLevel,

    pub scope_path: ScopePath,
    /// How many scopes this body's desugarings have generated so far.
    ///
    /// A desugaring runs here, where there is no mutable access to the scope tree, so the
    /// scopes it needs cannot be created in it. They are numbered against this instead,
    /// which keeps them distinct from one another and -- being a different kind of id --
    /// from every scope that is in the tree.
    pub generated_scopes: &'a mut u32,
}

impl<'a> AnalysisContext<'a> {
    /// A [`SubstitutionContext`] applying `mapping` to these definitions.
    pub fn substitution<'m>(&self, mapping: &'m ParamMapping) -> SubstitutionContext<'m>
    where
        'a: 'm,
    {
        SubstitutionContext::new(self.definitions, mapping, self.knowns, self.error_level)
    }

    /// A [`ResolutionContext`] for paths written in the body being analysed, along with the
    /// factory the entrypoints take their inference variables from.
    pub fn resolution(&mut self) -> (ResolutionContext<'_>, &mut UnknownFactory) {
        (
            ResolutionContext {
                definitions: self.definitions,
                scope_path: &self.scope_path,
                knowns: self.knowns,
                error_level: self.error_level,
            },
            self.unknown_factory,
        )
    }

    pub fn create_unknown_type(&mut self) -> UnknownType {
        self.unknown_factory.create_unknown_type()
    }

    pub fn create_local(&mut self, ident: Ident) -> Result<LocalId> {
        let type_ = Type::Unknown(self.create_unknown_type());
        let frame = self.binding_frames.last_mut()?;
        let binding_ident = LocalId::new(ident.clone());
        self.locals.insert(binding_ident.clone(), type_.clone());
        frame.add_binding(Binding::new(binding_ident.clone()));
        Ok(binding_ident)
    }

    pub fn parse_type(&mut self, type_: &syn::Type) -> Result<Type> {
        syn_type_to_type(
            self.definitions,
            &self.scope_path,
            type_,
            PathContext::Regular,
            self.knowns,
            Some(self.unknown_factory),
            self.error_level,
        )
    }

    pub fn local_type(&mut self, ident: &LocalId) -> Result<Type> {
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
                if type_.has_unknowns() {
                    let message = if type_.is_unknown() || type_.is_parameter() {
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
                const EXTRA_DETAILS: bool = true;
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
        self.new_type_substitutions.add_from(substitutions);
        Ok(())
    }

    /// The scope for a construct a desugaring generated at this point in the body.
    ///
    /// Not registered anywhere: nothing resolves a path inside generated code, which refers
    /// only to the locals the desugaring itself introduced.
    pub fn generated_scope(&mut self, kind: UnnamedScopeKind) -> ScopePath {
        let index = *self.generated_scopes;
        *self.generated_scopes += 1;
        self.scope_path.join(ScopePathComponent::unnamed(
            kind,
            UnnamedScopeId::generated(index),
        ))
    }

    /// Enter the scope [scope initialization](crate::scoped) created for the construct being
    /// analysed.
    ///
    /// The path is read off the scoped tree rather than rebuilt from the syntax, which is
    /// what keeps this walk from disagreeing with the one that created the scopes.
    pub fn enter_scope(&mut self, scope: &ScopePath) -> AnalysisContext<'_> {
        self.binding_frames
            .push_frame(BindingFrameKind::Block, scope.clone());
        AnalysisContext {
            scope_path: scope.clone(),
            generated_scopes: self.generated_scopes,
            pop_frame_on_drop: true,
            pop_break_target_on_drop: false,

            definitions: self.definitions,
            syn_repr: self.syn_repr,
            type_: self.type_,
            closure_return_type: self.closure_return_type.clone(),
            all_params: self.all_params,
            knowns: self.knowns,
            binding_frames: self.binding_frames,
            break_targets: self.break_targets,
            break_target_min_index: self.break_target_min_index,
            strength: self.strength,
            had_progress: self.had_progress,
            defer_numeric_fallback: self.defer_numeric_fallback,
            unknown_factory: self.unknown_factory,
            current_type_substitutions: self.current_type_substitutions,
            new_type_substitutions: self.new_type_substitutions,
            details: self.details,
            locals: self.locals,
            closures: self.closures,
            ensure_full_resolution: self.ensure_full_resolution,
            error_level: self.error_level,
        }
    }

    /// Enter the body of a closure: a nested scope, plus the return type a `return` inside
    /// it has to produce.
    pub fn enter_closure_scope(
        &mut self,
        scope: &ScopePath,
        return_type: Type,
    ) -> AnalysisContext<'_> {
        let mut context = self.enter_scope(scope);
        context.break_target_min_index = context.break_targets.len();
        context.closure_return_type = Some(return_type);
        context
    }

    /// Whether the expression being analysed is inside a closure body.
    pub fn in_closure(&self) -> bool {
        self.closure_return_type.is_some()
    }

    /// Reject a `break` or `continue` whose only possible target is outside the closure it
    /// is written in.
    pub fn reject_jump_out_of_closure(
        &self,
        kind: &str,
        id: ErrorId,
        label: Option<&Label>,
        span: &Span,
    ) -> Result<()> {
        if !self.in_closure() || self.break_target(label).is_some() {
            return Ok(());
        }
        bail!(Error::new(
            id,
            span,
            format!("`{kind}` in a closure cannot refer to a loop or block outside of the closure"),
            format!("`{kind}` cannot escape the closure"),
            self.error_level,
        ))
    }

    /// Enter the body of a loop or of a labeled block: a nested scope, plus the target a
    /// `break` inside it hands its value to.
    pub fn enter_break_target(
        &mut self,
        scope: &ScopePath,
        target: BreakTarget,
    ) -> AnalysisContext<'_> {
        let mut context = self.enter_scope(scope);
        context.break_targets.push(target);
        context.pop_break_target_on_drop = true;
        context
    }

    /// The type a `return` in the expression being analysed has to produce: the enclosing
    /// closure's return type inside a closure, or the function's own otherwise.
    pub fn return_type(&self) -> Option<Type> {
        match &self.closure_return_type {
            Some(type_) => Some(type_.clone()),
            None => self
                .type_
                .as_fn()
                .map(|fn_type| fn_type.return_type().clone()),
        }
    }

    /// The construct a `break` carrying `label` hands its value to.
    ///
    /// `None` when nothing enclosing matches: a `break` that targets nothing is reported
    /// during lowering, so there is nothing to check against here.
    pub fn break_target(&self, label: Option<&Label>) -> Option<&BreakTarget> {
        let reachable_break_targets = self
            .break_targets
            .get(self.break_target_min_index..)
            .unwrap_or_default();
        match label {
            Some(label) => reachable_break_targets
                .iter()
                .rev()
                .find(|target| target.label.as_ref() == Some(label)),
            // A `break` with no label leaves the innermost construct, and it is not allowed
            // to be a labeled block. One that lands on a labeled block is reported during
            // lowering, so it has nothing to check against here.
            None => reachable_break_targets
                .last()
                .filter(|target| !target.is_labeled_block),
        }
    }

    /// Apply a coercion at a coercion site: an argument, the initializer of an ascribed
    /// `let`, or the expression a block or a `return` hands back.
    ///
    /// Returns `true` when the caller has to leave the two types alone for this round. See
    /// [`Self::may_still_coerce`].
    pub fn coerce(&mut self, expr: &mut Expression, expected: &Type) -> Result<bool> {
        if let Some(coerced) = coerce_deref(self, expr, expected)?
            .or(coerce_unsize_to_dyn(self, expr, expected)?)
            .or(coerce_pointer(expr, expected)?)
        {
            *expr = coerced;
            *self.had_progress = true;
            return Ok(false);
        }
        Ok(self.may_still_coerce(expected, &expr.type_))
    }

    /// Whether a coercion from `provided` to `expected` is still to be expected in a later
    /// round, because one of the two is not settled yet.
    ///
    /// Equalizing the two now would pin them to each other, and the coercion a later round
    /// would have made then has no way back. Waiting goes on until the resolver is about to
    /// give up, rather than only while rounds are still making progress: the type a `*mut
    /// T` argument lands in takes a round of its own to settle, and the round that settles
    /// it is one where nothing else happened.
    pub fn may_still_coerce(&self, expected: &Type, provided: &Type) -> bool {
        if self.strength >= MAX_STRENGTH || self.ensure_full_resolution {
            return false;
        }
        // The type that was provided is not settled, so which coercion it needs -- if any
        // -- is not decided yet.
        if (expected.is_ref() || expected.is_pointer()) && provided.has_inference_variables() {
            return true;
        }
        // The expected type is not visible yet. A type a round has only just derived is
        // still recorded as the inference variable it started as -- the substitution
        // reaches the expression at the top of the next round -- so a place whose type
        // comes from elsewhere in the body, a field or a branch of an `if`, reads as
        // unknown here. Equalizing against it would pin the provided type into it, and the
        // coercion the next round would have made then has no way back.
        expected.is_inference_variable() && (provided.is_ref() || provided.is_pointer())
    }

    /// Turn the placeholder type parameters of a referenced item into fresh unknowns,
    /// so that they can be inferred at this use site.
    pub fn insert_unknowns_mapping(&mut self, params: &Parameters) -> ParamMapping {
        insert_unknowns_mapping(params, self.all_params.params(), self.unknown_factory)
    }
}

impl Drop for AnalysisContext<'_> {
    fn drop(&mut self) {
        if self.pop_frame_on_drop {
            if self.binding_frames.pop_frame().is_err() {
                eprintln!("binding_frames.pop_frame() failed in FunctionAnalysisContext::drop");
                std::process::exit(1);
            }
        }
        if self.pop_break_target_on_drop {
            self.break_targets.pop();
        }
    }
}

fn type_substitutions_multi<'a>(
    iter1: impl IntoIterator<Item = &'a Type>,
    iter2: impl IntoIterator<Item = &'a Type>,
) -> Option<ParamMapping> {
    let mut output = ParamMapping::new();
    let mut any_more_known = false;
    for item in iter1.into_iter().zip_longest(iter2) {
        let EitherOrBoth::Both(item1, item2) = item else {
            // iter length mismatch
            return None;
        };
        if item1 != item2 {
            if let Some(substitutions) = type_substitutions(item1, item2) {
                output.add_from(substitutions);
                any_more_known = true;
            } else if let Some(substitutions) = type_substitutions(item2, item1) {
                output.add_from(substitutions);
                any_more_known = true;
            } else {
                // incompatible type
                return None;
            }
        }
    }
    if any_more_known { Some(output) } else { None }
}

fn param_iter_substitutions<'a>(
    iter1: impl IntoIterator<Item = &'a ParameterValue>,
    iter2: impl IntoIterator<Item = &'a ParameterValue>,
) -> Option<ParamMapping> {
    let mut output = ParamMapping::new();
    let mut any_more_known = false;
    for item in iter1.into_iter().zip_longest(iter2) {
        let EitherOrBoth::Both(item1, item2) = item else {
            // iter length mismatch
            return None;
        };
        if item1 != item2 {
            match (item1, item2) {
                (ParameterValue::Type(item1), ParameterValue::Type(item2)) => {
                    if let Some(substitutions) = type_substitutions(item1, item2) {
                        output.add_from(substitutions);
                        any_more_known = true;
                    } else if let Some(substitutions) = type_substitutions(item2, item1) {
                        output.add_from(substitutions);
                        any_more_known = true;
                    } else {
                        // incompatible type
                        return None;
                    }
                }
                (ParameterValue::Const(item1), ParameterValue::Const(item2)) => {
                    if let Some(substitutions) = const_substitutions(item1, item2) {
                        output.add_from(substitutions);
                        any_more_known = true;
                    } else if let Some(substitutions) = const_substitutions(item2, item1) {
                        output.add_from(substitutions);
                        any_more_known = true;
                    } else {
                        // incompatible type
                        return None;
                    }
                }
                (ParameterValue::Type(_), ParameterValue::Const(_))
                | (ParameterValue::Const(_), ParameterValue::Type(_)) => {
                    // param kind mismatch
                    return None;
                }
            }
        }
    }
    if any_more_known { Some(output) } else { None }
}

// type1 is assumed to be more narrow than type2
pub fn type_substitutions(type1: &Type, type2: &Type) -> Option<ParamMapping> {
    if let (Type::Unknown(unknown1), Type::Unknown(unknown2)) = (type1, type2) {
        // Two inference variables: always rewrite the newer one to the older one. The
        // caller equalizes types in whichever order the expression happens to provide,
        // so without a fixed direction the two variables keep replacing each other and
        // the resolution loop never reaches a fixpoint.
        return Some(match unknown1.id().cmp(&unknown2.id()) {
            std::cmp::Ordering::Less => ParamMapping::from_type_pair(type2.clone(), type1.clone()),
            std::cmp::Ordering::Greater => {
                ParamMapping::from_type_pair(type1.clone(), type2.clone())
            }
            std::cmp::Ordering::Equal => ParamMapping::new(),
        });
    }
    if type2.is_unknown() || type2.is_infer() {
        // A projection on a bare inference variable is a question, not an answer: pinning
        // the variable on the other side to it would freeze a self type that the very same
        // round is about to resolve, and substitution replaces a mapped type without
        // revisiting what it was replaced with. Wait for the self type instead -- once it
        // is known, substitution promotes the projection and this becomes a real type.
        //
        //
        // The projection need not be the whole type, nor the variable its self type: a
        // method returning `&I::Output` hands back `&<_ as SliceIndex<[T]>>::Output`, and
        // `<S as Tr<_>>::Output` waits for `_` to pick the impl. What matters is that the
        // projection is the only place the variable occurs -- in
        // `fn(&_) -> <_ as ToOwned>::Owned` the `&_` lets a later round recover it.
        if type1.has_inference_variables_only_in_associated_types() {
            return Some(ParamMapping::new());
        }
        return Some(ParamMapping::from_type_pair(type2.clone(), type1.clone()));
    }
    if !type1.is_never() && !type1.is_unknown() && !type1.is_infer() && type2.is_never() {
        // Never can coerce to any other type.
        return Some(ParamMapping::new());
    }

    match (type1, type2) {
        (Type::Numeric(inner_type1), Type::Numeric(inner_type2)) => {
            if ((inner_type1.is_known_integer() || inner_type1.is_unknown_integer())
                && inner_type2.is_unknown_integer())
                || ((inner_type1.is_known_float() || inner_type1.is_unknown_float())
                    && inner_type2.is_unknown_float())
            {
                Some(ParamMapping::from_type_pair(type2.clone(), type1.clone()))
            } else {
                None
            }
        }
        (Type::Slice(type1), Type::Slice(type2)) => type_substitutions(type1.item(), type2.item()),
        // The item and the length are unified together, as one parameter list, so that a
        // length mismatch is reported the same way a type mismatch is and an unknown length
        // is inferred from the other side.
        (Type::Array(type1), Type::Array(type2)) => param_iter_substitutions(
            &[
                ParameterValue::Type(type1.item().clone()),
                ParameterValue::Const(type1.length().clone()),
            ],
            &[
                ParameterValue::Type(type2.item().clone()),
                ParameterValue::Const(type2.length().clone()),
            ],
        ),
        (Type::Tuple(type1), Type::Tuple(type2)) => {
            type_substitutions_multi(type1.fields(), type2.fields())
        }
        (Type::Enum(type1), Type::Enum(type2)) => {
            param_iter_substitutions(type1.params(), type2.params())
        }
        (Type::Struct(type1), Type::Struct(type2)) => {
            param_iter_substitutions(type1.params(), type2.params())
        }
        (Type::Union(type1), Type::Union(type2)) => {
            param_iter_substitutions(type1.params(), type2.params())
        }
        (Type::Fn(type1), Type::Fn(type2)) => type_substitutions_multi(
            once(type1.return_type()).chain(type1.arguments()),
            once(type2.return_type()).chain(type2.arguments()),
        ),
        (Type::Ref(type1), Type::Ref(type2)) if type1.is_mutable() == type2.is_mutable() => {
            type_substitutions(type1.target(), type2.target())
        }
        (Type::Pointer(type1), Type::Pointer(type2))
            if type1.is_mutable() == type2.is_mutable() =>
        {
            type_substitutions(type1.target(), type2.target())
        }
        (Type::AssociatedType(type1), Type::AssociatedType(type2)) => {
            if type1.ident() == type2.ident()
                && type1.trait_().trait_() == type2.trait_().trait_()
                && let Some(substitutions) = param_iter_substitutions(
                    once(&ParameterValue::Type(type1.self_type().clone()))
                        .chain(type1.trait_().params()),
                    once(&ParameterValue::Type(type2.self_type().clone()))
                        .chain(type2.trait_().params()),
                )
            {
                Some(substitutions)
            } else {
                // They could be the same, but we don't have enough information yet.
                Some(ParamMapping::new())
            }
        }
        // An inference variable can take the projection as its value,
        // but the inverse is forbidden.
        (Type::Unknown(_) | Type::Infer, Type::AssociatedType(_)) => None,
        // They could be the same, but we don't have enough information yet.
        (Type::AssociatedType(_), _) | (_, Type::AssociatedType(_)) => Some(ParamMapping::new()),
        (Type::Unknown(_), Type::Never) => {
            Some(ParamMapping::from_type_pair(type1.clone(), type2.clone()))
        }
        _ => None,
    }
}

// value1 is assumed to be more narrow than value2
pub fn const_substitutions(
    value1: &ConstParameterValue,
    value2: &ConstParameterValue,
) -> Option<ParamMapping> {
    if let (ConstParameterValue::Unknown(unknown1), ConstParameterValue::Unknown(unknown2)) =
        (value1, value2)
    {
        // Two inference variables: always rewrite the newer one to the older one. The
        // caller equalizes types in whichever order the expression happens to provide,
        // so without a fixed direction the two variables keep replacing each other and
        // the resolution loop never reaches a fixpoint.
        return Some(match unknown1.id().cmp(&unknown2.id()) {
            std::cmp::Ordering::Less => {
                ParamMapping::from_const_pair(value2.clone(), value1.clone())
            }
            std::cmp::Ordering::Greater => {
                ParamMapping::from_const_pair(value1.clone(), value2.clone())
            }
            std::cmp::Ordering::Equal => ParamMapping::new(),
        });
    }
    if value2.is_unknown() | value2.is_infer() {
        return Some(ParamMapping::from_const_pair(
            value2.clone(),
            value1.clone(),
        ));
    }

    None
}
