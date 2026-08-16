use {
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result, ScopePath,
        analysis::{LocalBindingIdent, resolver::SynFnOrConst},
        bail,
        binding::{BindingFrameKind, BindingFrames},
        context::InterpreterContext,
        definitions::{TypeParameter, TypeParameters},
        error::ErrorDetail,
        name_resolver::PathContext,
        scope_path::ScopePathComponent,
        type_::{Type, UnknownType},
        type_inference::syn_type_to_type_with_binding_frames,
    },
    indexmap::IndexMap,
    itertools::{EitherOrBoth, Itertools},
    proc_macro2::Span,
    std::iter::once,
};

pub const MAX_STRENGTH: u32 = 4;

pub struct AnalysisContext<'a> {
    pub interpreter: &'a InterpreterContext,
    pub syn_repr: &'a SynFnOrConst,
    pub type_: &'a Type,
    pub known_params: &'a [TypeParameter],
    pub binding_frames: &'a mut BindingFrames,
    /// ```text
    /// ≥1 - infer left side of binary / base of unary based on return type;
    /// ≥1 - infer right side of binary based on trait impls;
    /// ≥1 - if condition;
    /// <2 - promote errors ignored, ≥2 - promote errors returned;
    /// 3 - numeric type fallback;
    /// 4 (max) - lets promotion see the types the fallback settled on. Promotion reads
    ///     operand types recorded by the previous pass, so `1 == 2` and `2.ne(x)` can
    ///     only resolve an iteration after the fallback ran.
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

impl<'a> AnalysisContext<'a> {
    pub fn reborrow(&mut self) -> AnalysisContext<'_> {
        AnalysisContext {
            interpreter: self.interpreter,
            syn_repr: self.syn_repr,
            type_: self.type_,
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

    pub fn enter_scope(&mut self, component: ScopePathComponent) -> AnalysisContext<'_> {
        let new_scope_path = self.scope_path.join(component);
        self.binding_frames
            .push_frame(BindingFrameKind::Block, new_scope_path.clone());
        let mut scope = self.reborrow();
        scope.scope_path = new_scope_path;
        scope.pop_frame_on_drop = true;
        scope
    }

    /// Turn the placeholder type parameters of a referenced item into fresh unknowns,
    /// so that they can be inferred at this use site.
    pub fn insert_unknowns_mapping(&mut self, params: &TypeParameters) -> IndexMap<Type, Type> {
        let mut mapping = IndexMap::new();
        for (param, value) in params.params().iter().zip(params.values()) {
            let Some(value_param) = value.as_generic_parameter() else {
                // Param is already set to a known type,
                // so we don't need to map it to an unknown.
                continue;
            };
            let placeholder = if value_param == param {
                // The parameter was never instantiated.
                param
            } else if !self.known_params.contains(value_param) {
                // The parameter was instantiated with a parameter declared elsewhere.
                // That happens when a path resolves an item through a type that still
                // carries its own parameters: `S::new` instantiates the `impl<T>`
                // parameter with `S`'s `T`. Neither is in scope here, so from this use
                // site it's just another type to infer.
                value_param
            } else {
                // Param is already set to a known param.
                continue;
            };
            let key = Type::GenericParameter(placeholder.clone());
            if mapping.contains_key(&key) {
                continue;
            }
            mapping.insert(key, self.create_unknown_type().into());
        }
        mapping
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
    if let (Type::Unknown(unknown1), Type::Unknown(unknown2)) = (type1, type2) {
        // Two inference variables: always rewrite the newer one to the older one. The
        // caller equalizes types in whichever order the expression happens to provide,
        // so without a fixed direction the two variables keep replacing each other and
        // the resolution loop never reaches a fixpoint.
        return Some(match unknown1.id().cmp(&unknown2.id()) {
            std::cmp::Ordering::Less => vec![(type2.clone(), type1.clone())],
            std::cmp::Ordering::Greater => vec![(type1.clone(), type2.clone())],
            std::cmp::Ordering::Equal => Vec::new(),
        });
    }
    if type2.is_unknown() {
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
