use {
    crate::{
        ScopePath,
        analysis::{Block, LocalBindingIdent},
        binding::{BindingFrameKind, BindingFrames},
        context::InterpreterContext,
        definitions::FunctionDefinition,
        executor::syn_type_to_type_with_binding_frames,
        name_resolver::PathContext,
        scope_path::ScopePathComponent,
        type_::{Type, UnknownType},
    },
    anyhow::{Context, format_err},
    indexmap::IndexMap,
    itertools::{EitherOrBoth, Itertools},
    std::{iter::once, mem},
};

pub struct FunctionAnalysisContext<'a> {
    pub definition: &'a FunctionDefinition,
    pub interpreter: &'a InterpreterContext,
    pub binding_frames: &'a mut BindingFrames,
    pub had_progress: &'a mut bool,
    pub next_unknown_type_id: &'a mut u64,
    pub current_type_substitutions: &'a mut IndexMap<Type, Type>,
    pub new_type_substitutions: &'a mut IndexMap<Type, Type>,
    pub locals: &'a mut IndexMap<LocalBindingIdent, Type>,
    pub pop_frame_on_drop: bool,

    pub scope_path: ScopePath,
    // pub expected_return_type: Option<&'a Type>,
}

impl<'a> FunctionAnalysisContext<'a> {
    pub fn reborrow(&mut self) -> FunctionAnalysisContext<'_> {
        FunctionAnalysisContext {
            definition: self.definition,
            interpreter: self.interpreter,
            binding_frames: self.binding_frames,
            current_type_substitutions: self.current_type_substitutions,
            new_type_substitutions: self.new_type_substitutions,
            locals: self.locals,
            had_progress: self.had_progress,
            next_unknown_type_id: self.next_unknown_type_id,
            scope_path: self.scope_path.clone(),
            pop_frame_on_drop: false,
            // expected_return_type: self.expected_return_type,
        }
    }

    pub fn create_unknown_type(&mut self) -> UnknownType {
        let value = UnknownType::new(*self.next_unknown_type_id);
        *self.next_unknown_type_id += 1;
        value
    }

    pub fn parse_type(&self, type_: &syn::Type) -> anyhow::Result<Type> {
        syn_type_to_type_with_binding_frames(
            self.interpreter,
            &self.scope_path,
            type_,
            Some(self.binding_frames),
            PathContext::Expression,
        )
    }

    pub fn local_type(&mut self, ident: &LocalBindingIdent) -> anyhow::Result<Type> {
        self.locals
            .get(ident)
            .cloned()
            .context("unknown local ident")
    }

    pub fn equalize_types(&mut self, type1: &Type, type2: &Type) -> anyhow::Result<()> {
        if type1 == type2 {
            return Ok(());
        }

        let substitutions = type_substitutions(type1, type2)
            .or_else(|| type_substitutions(type2, type1))
            .ok_or_else(|| format_err!("incompatible types: {type1:?} vs {type2:?}"))?;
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
    if !type1.is_never() && type2.is_never() {
        // Never can coerce to any other type.
        return Some(vec![]);
    }

    match (type1, type2) {
        (Type::Numeric(inner_type1), Type::Numeric(inner_type2)) => {
            if (inner_type1.is_known_integer() && inner_type2.is_unknown_integer())
                || (inner_type1.is_known_float() && inner_type2.is_unknown_float())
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
                None
            }
        }
        _ => None,
    }
}

pub fn resolve_function(
    context: &InterpreterContext,
    function: &FunctionDefinition,
) -> anyhow::Result<()> {
    println!("analysing `{}`", function.fn_scope_path());
    let mut had_progress = false;
    let mut next_unknown_type_id = 1;
    let mut binding_frames = BindingFrames::new();
    let frame =
        binding_frames.push_frame(BindingFrameKind::Function, function.fn_scope_path().clone());
    frame.add_generics(function.generics().current_mapping());
    frame.add_bounds(function.generics().bounds());
    if let Some(impl_generics) = function.impl_or_trait_generics() {
        frame.add_bounds(impl_generics.bounds());
    }
    let mut current_type_substitutions = IndexMap::new();
    let mut new_type_substitutions = IndexMap::new();
    let mut locals = IndexMap::new();
    // TODO: init argument patterns

    let mut context = FunctionAnalysisContext {
        interpreter: context,
        definition: function,
        binding_frames: &mut binding_frames,
        pop_frame_on_drop: true,
        current_type_substitutions: &mut current_type_substitutions,
        new_type_substitutions: &mut new_type_substitutions,
        locals: &mut locals,
        scope_path: function.fn_scope_path().clone(),
        had_progress: &mut had_progress,
        next_unknown_type_id: &mut next_unknown_type_id,
    };

    let block = function
        .implementation()
        .block()
        .context("function has no body")?;

    let mut block = Block::new(block.clone(), &mut context)?;

    loop {
        *context.had_progress = false;

        for local in context.locals.values_mut() {
            *local = local.substitute_params(
                context.interpreter,
                function.ident().span(),
                context.current_type_substitutions,
            )?;
        }
        let result = block.resolve(&mut context);
        for type_ in block.returned_types() {
            context.equalize_types(&type_, function.fn_type().return_type())?;
        }

        context.current_type_substitutions.clear();
        if !context.new_type_substitutions.is_empty() {
            *context.had_progress = true;
            println!("-------------------\nblock: {block:#?}");
            println!(
                "new_type_substitutions: {:?}",
                context.new_type_substitutions
            );
        }
        mem::swap(
            context.current_type_substitutions,
            context.new_type_substitutions,
        );

        //     while let Some((from, to)) = context.new_type_substitutions.pop_front() {
        //         context
        //             .current_type_substitutions
        //             .insert(from.clone(), to.clone());
        //         let mapping = once((from.clone(), to.clone())).collect();
        //         for (from, to) in context.new_type_substitutions.iter_mut() {
        //             *from = from.substitute_params(
        //                 context.interpreter,
        //                 function.ident().span(),
        //                 &mapping,
        //             )?;
        //             *to = to.substitute_params(
        //                 context.interpreter,
        //                 function.ident().span(),
        //                 &mapping,
        //             )?;
        //         }
        //     }
        // }
        if !*context.had_progress {
            result?;
            break;
        }
    }

    drop(context);
    binding_frames.close()?;

    println!("resolved: {block:#?}");

    // TODO: check that everything is inferred
    Ok(())
}
