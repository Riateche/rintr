use {
    crate::{
        ErrorLevel, Result, ScopePath,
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
            Binding, BindingFrameKind, BindingFrames, LocalId, insert_unknowns_mapping,
            resolver::SynFnOrConst,
        },
    },
    indexmap::IndexMap,
    itertools::{EitherOrBoth, Itertools},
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

#[derive(Debug, Clone, PartialEq)]
pub struct Closure {
    pub type_: ClosureType,
    pub arguments: Vec<Type>,
    pub return_type: Type,
    pub move_: Option<Token![move]>,
    // TODO: receiver_type (Fn, FnMut, FnOnce), captures and their types
    pub spans: Arc<ClosureSpans>,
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
    pub unknown_factory: &'a mut UnknownFactory,
    pub details: &'a mut Vec<ErrorDetail>,
    pub locals: &'a mut IndexMap<LocalId, Type>,
    pub closures: &'a mut IndexMap<ScopePath, Closure>,
    pub pop_frame_on_drop: bool,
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

            definitions: self.definitions,
            syn_repr: self.syn_repr,
            type_: self.type_,
            all_params: self.all_params,
            knowns: self.knowns,
            binding_frames: self.binding_frames,
            unknown_factory: self.unknown_factory,
            details: self.details,
            locals: self.locals,
            closures: self.closures,
            error_level: self.error_level,
        }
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
