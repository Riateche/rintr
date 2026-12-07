use {
    crate::{
        ErrorLevel, Result, ScopePath,
        definitions::{
            Knowns, ParamMapping, Parameters, SubstitutionContext, UnknownConstParamValue,
        },
        error::ErrorDetail,
        packages::Definitions,
        path_resolver::{PathContext, ResolutionContext},
        scope::{UnnamedScopeId, UnnamedScopeKind},
        scope_path::ScopePathComponent,
        scoped::ClosureSpans,
        type_::{ClosureType, Type, TypeParseContext, UnknownType, syn_type_to_type},
        type_check::{
            Binding, BindingFrameKind, BindingFrames, LocalId, insert_unknowns_mapping,
            resolver::SynFnOrConst,
        },
    },
    indexmap::IndexMap,
    std::sync::Arc,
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

    /// A factory whose first variable has the id `first_id`.
    pub fn starting_at(first_id: u64) -> Self {
        Self {
            next_unknown_id: first_id,
        }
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
            &mut TypeParseContext::with_unknowns(self.unknown_factory),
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
