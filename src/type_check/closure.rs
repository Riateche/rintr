use {
    super::{expression::ExpressionKind, local::LocalInitValue, statement::Statement},
    crate::{
        Context, Error, ErrorId, ErrorLevel, Result, ScopePath, bail,
        definitions::{
            EnclosingGenerics, FieldDefinition, FunctionDefinition, Knowns, ParamMapping,
            Parameters, StructDefinition, TraitPath,
        },
        ensure,
        packages::Definitions,
        type_::{ClosureType, StructType, Type},
        type_check::{
            BlockOrExpression, CastAction, FunctionBody, LocalId,
            block::Block,
            context::{AnalysisContext, MAX_STRENGTH},
            expression::{
                CallExpression, CastExpression, ClosureExpression, Expression,
                FieldAccessExpression, FieldAccessKind, FieldValue, FunctionPointerExpression,
                LocalBindingValueExpression, StructOrVariantExpression, UnaryExpression,
            },
            local::Local,
            pattern::PatternKind,
            resolver::{create_argument_local, create_self_local},
            visit::{Node, NodeMut, visit, visit_direct_children, visit_mut},
        },
        well_known::WELL_KNOWN,
    },
    indexmap::{IndexMap, map::Entry},
    itertools::Itertools,
    std::{cmp::max, iter::once, mem},
    syn::{Ident, Token},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClosureKind {
    Fn,
    FnMut,
    FnOnce,
}

impl ClosureKind {
    pub fn trait_path(self) -> &'static TraitPath {
        match self {
            ClosureKind::Fn => &WELL_KNOWN.traits.fn_,
            ClosureKind::FnMut => &WELL_KNOWN.traits.fn_mut,
            ClosureKind::FnOnce => &WELL_KNOWN.traits.fn_once,
        }
    }

    /// The kind `trait_path` names, if it is one of the `Fn` traits.
    pub fn from_trait_path(trait_path: &TraitPath) -> Option<Self> {
        [ClosureKind::Fn, ClosureKind::FnMut, ClosureKind::FnOnce]
            .into_iter()
            .find(|kind| kind.trait_path() == trait_path)
    }

    /// Whether a closure of this kind implements the trait of kind `required`: one that
    /// can be called through a shared reference can be called in the other ways too.
    pub fn implements(self, required: ClosureKind) -> bool {
        match (self, required) {
            (ClosureKind::Fn, _)
            | (ClosureKind::FnMut, ClosureKind::FnMut | ClosureKind::FnOnce)
            | (ClosureKind::FnOnce, ClosureKind::FnOnce) => true,
            (ClosureKind::FnMut, ClosureKind::Fn)
            | (ClosureKind::FnOnce, ClosureKind::Fn | ClosureKind::FnMut) => false,
        }
    }

    /// The name of the trait, as it is written.
    pub fn trait_name(self) -> &'static str {
        match self {
            ClosureKind::Fn => "Fn",
            ClosureKind::FnMut => "FnMut",
            ClosureKind::FnOnce => "FnOnce",
        }
    }

    /// The name of the one method the trait declares.
    pub fn trait_fn_name(self) -> &'static str {
        match self {
            ClosureKind::Fn => "call",
            ClosureKind::FnMut => "call_mut",
            ClosureKind::FnOnce => "call_once",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CaptureMode {
    Ref,
    RefMut,
    Move,
    // `UniqueImmBorrow` is not supported yet.
}

#[derive(Debug, Clone)]
pub struct ResolvedClosure {
    pub struct_definition: StructDefinition,
    pub kind: ClosureKind,
    pub fn_: Option<FunctionDefinition>,
    pub fn_mut: Option<FunctionDefinition>,
    pub fn_once: FunctionDefinition,
}

fn collect_closure_locals(closure: &ClosureExpression) -> Result<IndexMap<LocalId, Type>> {
    let mut closure_locals = IndexMap::new();

    let mut collect_closure_locals = |node: Node<'_>| {
        if let Node::Pattern(pattern) = node
            && let PatternKind::NewBinding(binding) = pattern.kind()
        {
            closure_locals.insert(
                binding.local_id().clone(),
                binding.local_type(&pattern.type_),
            );
        }
        Ok(())
    };
    for argument in &closure.arguments {
        visit(Node::Pattern(argument), &mut collect_closure_locals)?;
    }
    visit(Node::Expression(&closure.body), &mut collect_closure_locals)?;
    Ok(closure_locals)
}

type CapturesMap = IndexMap<LocalId, (CaptureMode, FieldDefinition)>;

/// What desugaring a closure needs to know about the item the closure is written in.
#[derive(Clone, Copy)]
pub struct ClosureEnv<'a> {
    pub definitions: Definitions<'a>,
    /// The generic parameters in scope where the closure is written.
    pub all_params: &'a Parameters,
    pub knowns: &'a Knowns,
}

/// A captured local with the way it is held and the type of the field that holds it.
pub type Capture = (LocalId, CaptureMode, Type);

/// How the types of the body around a closure are read while its captures are worked
/// out. The fixpoint loop reads them off the tree. The single-pass checker works the
/// captures out before it writes what it inferred into the tree, so it looks them up.
pub struct CaptureTypes<'a> {
    /// The type that a type written in the tree stands for.
    pub resolve: &'a dyn Fn(&Type) -> Result<Type>,
    pub local_type: &'a dyn Fn(&LocalId) -> Result<Type>,
    /// What a closure that is still a closure expression captures: each local with the
    /// way it is held and the type of the field that holds it. `None` for a closure that
    /// nothing is known about.
    pub nested: &'a dyn Fn(&ScopePath) -> Option<Vec<Capture>>,
}

fn collect_closure_captures(
    env: ClosureEnv<'_>,
    types: &CaptureTypes<'_>,
    closure: &ClosureExpression,
    closure_locals: &IndexMap<LocalId, Type>,
) -> Result<(CapturesMap, ClosureKind)> {
    let mut captures = IndexMap::new();
    let mut max_required_capture_mode = CaptureMode::Ref;
    for (local_id, required_capture_mode) in expr_captures(&closure.body, env, types)?.into_items()
    {
        if closure_locals.contains_key(&local_id) {
            continue;
        }
        max_required_capture_mode = max(max_required_capture_mode, required_capture_mode);
        let index = captures.len();
        let final_capture_mode = if closure.move_.is_some() {
            CaptureMode::Move
        } else {
            required_capture_mode
        };
        let local_type = (types.local_type)(&local_id)?;
        let captured_type = match final_capture_mode {
            CaptureMode::Ref => Type::new_ref(local_type),
            CaptureMode::RefMut => Type::new_ref_mut(local_type),
            CaptureMode::Move => local_type,
        };
        let field = FieldDefinition::new(
            Some(local_id.ident().clone()),
            captured_type,
            index,
            local_id.ident().span().clone(),
        );
        captures.insert(local_id, (final_capture_mode, field));
    }

    ensure!(
        captures.keys().map(|local| local.ident()).all_unique(),
        ErrorLevel::Detailed,
        "expected all capture names to be unique"
    );

    let closure_kind = match max_required_capture_mode {
        CaptureMode::Ref => ClosureKind::Fn,
        CaptureMode::RefMut => ClosureKind::FnMut,
        CaptureMode::Move => ClosureKind::FnOnce,
    };
    Ok((captures, closure_kind))
}

fn desugar_capture_usage(
    expr: &mut Expression,
    captures: &CapturesMap,
    closure_kind: ClosureKind,
    struct_definition: &StructDefinition,
    self_local_id: &LocalId,
    self_arg_type: &Type,
) -> Result<()> {
    let ExpressionKind::LocalBindingValue(kind) = &mut expr.kind else {
        return Ok(());
    };
    let Some((mode, field)) = captures.get(&kind.local_id) else {
        return Ok(());
    };
    let self_value_expr = Expression {
        kind: LocalBindingValueExpression {
            local_id: self_local_id.clone(),
            span: expr.span.clone(),
        }
        .into(),
        type_: self_arg_type.clone(),
        span: expr.span.clone(),
    };
    let field_access = ExpressionKind::FieldAccess(FieldAccessExpression {
        kind: Some(FieldAccessKind::Struct(struct_definition.clone())),
        base: Box::new(match closure_kind {
            ClosureKind::Fn | ClosureKind::FnMut => Expression {
                kind: UnaryExpression {
                    base: Box::new(self_value_expr),
                    is_mutable_place: false,
                    op: syn::UnOp::Deref(Token![*](expr.span.clone())),
                    span: expr.span.clone(),
                }
                .into(),
                type_: struct_definition.as_type().into(),
                span: expr.span.clone(),
            },
            ClosureKind::FnOnce => self_value_expr,
        }),
        is_mutable_place: false,
        member: syn::Member::Named(kind.local_id.ident().clone()),
        base_span: expr.span.clone(),
        span: expr.span.clone(),
    });
    match mode {
        CaptureMode::Ref | CaptureMode::RefMut => {
            expr.kind = UnaryExpression {
                base: Box::new(Expression {
                    kind: field_access,
                    type_: field.type_().clone(),
                    span: expr.span.clone(),
                }),
                is_mutable_place: false,
                op: syn::UnOp::Deref(Token![*](expr.span.clone())),
                span: expr.span.clone(),
            }
            .into()
        }
        CaptureMode::Move => {
            expr.kind = field_access;
        }
    }

    Ok(())
}

fn desugar_closure(context: &mut AnalysisContext<'_>, expr: &mut Expression) -> Result<()> {
    let ExpressionKind::Closure(closure) = &mut expr.kind else {
        return Ok(());
    };
    // The declared return type rather than the body's: a body that only diverges has type
    // `!` while the closure returns whatever its `return` expressions hand back.
    let closure_return_type = context
        .closures
        .get(&closure.scope_path)
        .context(ErrorLevel::Detailed, "missing registered closure")?
        .return_type
        .clone();
    // Desugaring runs after the body has resolved, so the descriptor is a pass behind what
    // the resolve just worked out.
    let closure_return_type = substituted_type(context, &closure_return_type)?;
    if closure.arguments.iter().any(|arg| arg.type_.has_unknowns())
        || closure.body.type_.has_unknowns()
        || closure_return_type.has_unknowns()
    {
        return Ok(());
    }

    // The body has to be completely resolved before it is moved into the cache, because
    // nothing resolves it again afterwards -- so this runs at the settings of the resolution
    // loop's own final pass, which is what makes the promotions an operator or an index needs
    // happen.
    let body_result = {
        let mut closure_context =
            context.enter_closure_scope(&closure.scope_path, closure_return_type.clone());
        closure_context.ensure_full_resolution = true;
        closure_context.strength = MAX_STRENGTH;
        closure.body.resolve(&mut closure_context)
    };
    if body_result.is_err() {
        return Ok(());
    }

    // Desugar nested closures first.
    desugar_closures_in_expr(context, &mut closure.body)?;

    let env = ClosureEnv {
        definitions: context.definitions,
        all_params: context.all_params,
        knowns: context.knowns,
    };
    let argument_types = closure
        .arguments
        .iter()
        .map(|argument| argument.type_.clone())
        .collect_vec();
    let plan = {
        let locals = &*context.locals;
        let types = CaptureTypes {
            resolve: &|type_| Ok(type_.clone()),
            local_type: &|local| {
                locals
                    .get(local)
                    .cloned()
                    .context(ErrorLevel::Detailed, "unknown local")
            },
            nested: &|_| None,
        };
        plan_closure(env, &types, closure, &argument_types, &closure_return_type)?
    };
    let Some(plan) = plan else {
        return Ok(());
    };
    let closure_type = ClosureType::new(closure.scope_path.clone());
    let locals = &*context.locals;
    install_closure(env, expr, &plan, &|local| {
        locals
            .get(local)
            .cloned()
            .context(ErrorLevel::Detailed, "unknown local ident")
    })?;
    *context.had_progress = true;
    let mapping = ParamMapping::from_type_pair(closure_type.into(), plan.struct_type().into());
    *context.current_type_substitutions = context
        .current_type_substitutions
        .substitute_params(context.substitution(&mapping))?;
    *context.new_type_substitutions = context
        .new_type_substitutions
        .substitute_params(context.substitution(&mapping))?;
    context.new_type_substitutions.add_from(mapping);

    Ok(())
}

/// What a closure turns into: the struct that holds its captures and the functions that
/// implement the `Fn` traits for it.
pub struct ClosurePlan {
    captures: CapturesMap,
    resolved: ResolvedClosure,
    /// The function the body of the closure becomes.
    fn_definition: FunctionDefinition,
    return_type: Type,
}

impl ClosurePlan {
    pub fn kind(&self) -> ClosureKind {
        self.resolved.kind
    }

    pub fn struct_type(&self) -> StructType {
        self.resolved.struct_definition.as_type()
    }

    /// Each captured local with the way it is held and the type of the field that holds
    /// it.
    pub fn captures(&self) -> Vec<Capture> {
        self.captures
            .iter()
            .map(|(local, (mode, field))| (local.clone(), *mode, field.type_().clone()))
            .collect()
    }
}

/// The type a closure has once it is desugared. It does not depend on what the closure
/// captures.
pub fn closure_struct_type(env: ClosureEnv<'_>, scope_path: &ScopePath) -> StructType {
    StructDefinition::new_closure(scope_path.clone(), IndexMap::new(), env.all_params.clone())
        .as_type()
}

/// Work out what `closure` captures and which of the `Fn` traits it implements, and
/// register the struct and the functions it turns into. From here on the closure is known
/// wherever its type is mentioned. The closure expression itself is left as it is: see
/// [`install_closure`].
///
/// `argument_types` and `return_type` are the signature of the closure. Returns `None`
/// when the type of a capture is not known yet.
pub fn plan_closure(
    env: ClosureEnv<'_>,
    types: &CaptureTypes<'_>,
    closure: &ClosureExpression,
    argument_types: &[Type],
    return_type: &Type,
) -> Result<Option<ClosurePlan>> {
    // Collect all locals of the closure.
    let closure_locals = collect_closure_locals(closure)?;

    // Collect the captures (all locals that are not in the closure's locals)
    // and determine their capture mode and the overall required capture mode.
    let (captures, closure_kind) = collect_closure_captures(env, types, closure, &closure_locals)?;
    if captures
        .values()
        .any(|(_, field)| field.type_().has_unknowns())
    {
        return Ok(None);
    }

    // Create and register `StructDefinition` that determines byte representation of the closure
    // and enables field access. The closure is generic over every parameter the enclosing
    // item declares, so a capture, an argument, the return type or the body can name any of
    // them and still be substituted at each call site.
    let struct_definition = StructDefinition::new_closure(
        closure.scope_path.clone(),
        captures
            .iter()
            .map(|(local, (_mode, field))| (local.ident().clone(), field.clone()))
            .collect(),
        env.all_params.clone(),
    );
    let closure_struct_type = struct_definition.as_type();

    // Create `FunctionDefinition` for calling the closure.
    let fn_definition = FunctionDefinition::new_closure(
        &closure_struct_type,
        closure_kind,
        &closure.spans,
        argument_types.to_vec(),
        return_type.clone(),
        EnclosingGenerics {
            params: env.all_params.clone(),
            knowns: env.knowns.clone(),
        },
        env.definitions,
    )?;

    // Construct redirect impls.
    let real = DesugaredClosure {
        expression: closure,
        argument_types,
        struct_type: &closure_struct_type,
        return_type,
        kind: closure_kind,
        fn_definition: &fn_definition,
    };
    let fn_;
    let fn_mut;
    let fn_once;
    match closure_kind {
        ClosureKind::Fn => {
            fn_once = create_closure_redirect_fn(&real, ClosureKind::FnOnce, env)?;
            fn_mut = Some(create_closure_redirect_fn(&real, ClosureKind::FnMut, env)?);
            fn_ = Some(fn_definition.clone());
        }
        ClosureKind::FnMut => {
            fn_once = create_closure_redirect_fn(&real, ClosureKind::FnOnce, env)?;
            fn_mut = Some(fn_definition.clone());
            fn_ = None;
        }
        ClosureKind::FnOnce => {
            fn_once = fn_definition.clone();
            fn_mut = None;
            fn_ = None;
        }
    }
    let resolved = ResolvedClosure {
        struct_definition,
        kind: closure_kind,
        fn_,
        fn_mut,
        fn_once,
    };
    // Overwriting rather than refusing: a repeat means an earlier pass was interrupted after
    // registering, and what it registered is what this pass just rebuilt. Refusing would
    // report the collision in place of whatever interrupted that pass.
    env.definitions
        .package_caches(closure.scope_path.package_id())?
        .resolved_closures
        .lock()
        .insert(
            ClosureType::new(closure.scope_path.clone()),
            resolved.clone(),
        );

    Ok(Some(ClosurePlan {
        captures,
        resolved,
        fn_definition,
        return_type: return_type.clone(),
    }))
}

/// Move the body of the closure expression `expr` into the function `plan` made for it,
/// and replace the expression by the constructor of the struct that holds its captures.
///
/// The types in the closure have to be final, and the closures in its body have to be
/// installed already.
pub fn install_closure(
    env: ClosureEnv<'_>,
    expr: &mut Expression,
    plan: &ClosurePlan,
    local_type: &dyn Fn(&LocalId) -> Result<Type>,
) -> Result<()> {
    let ExpressionKind::Closure(closure) = &mut expr.kind else {
        bail!(ErrorLevel::Detailed, "expected a closure expression");
    };
    let ClosurePlan {
        captures,
        resolved,
        fn_definition,
        return_type,
    } = plan;
    let struct_definition = &resolved.struct_definition;
    let closure_kind = resolved.kind;
    let closure_struct_type = struct_definition.as_type();

    // Create locals for accessing the closure's arguments, just like we do for regular functions.
    let self_ident = Ident::new("self", closure.spans.or1_token.span.clone());
    let self_local_id = LocalId::new(self_ident.clone());
    let self_arg_type = self_arg_type(&closure_struct_type, closure_kind);
    let mut closure_locals = collect_closure_locals(closure)?;
    closure_locals.insert(self_local_id.clone(), self_arg_type.clone());
    let self_local = create_self_local(
        env.definitions,
        self_ident,
        self_local_id.clone(),
        self_arg_type.clone(),
        closure.spans.or1_token.span.clone(),
    );

    let mut arg_locals = Vec::new();

    for (pos, argument) in closure.arguments.iter().enumerate() {
        let local = Local {
            pattern: argument.clone(),
            type_ascription: Some(argument.type_.clone()),
            // Adjust index for `self` argument.
            init_value: Some(LocalInitValue::Argument(pos + 1)),
            diverge: None,
            span: argument.syn_repr.span().into_owned(),
        };
        arg_locals.push(local);
    }

    // Replace usage of captures with `self.<capture_name>`.
    visit_mut(NodeMut::Expression(&mut closure.body), &mut |node| {
        if let NodeMut::Expression(expr) = node {
            desugar_capture_usage(
                expr,
                captures,
                closure_kind,
                struct_definition,
                &self_local_id,
                &self_arg_type,
            )?;
        }
        Ok(())
    })?;

    // Construct desugared closure body.
    let body = FunctionBody::new(
        closure_locals,
        return_type.clone(),
        Block {
            close_brace: closure.body.span.clone(),
            statements: once(self_local)
                .chain(arg_locals.iter().cloned())
                .map(Box::new)
                .map(Statement::Local)
                .chain(once(Statement::Expr(
                    Box::new((*closure.body).clone()),
                    None,
                )))
                .collect(),
        },
        env.knowns.clone(),
        closure.spans.clone().into(),
    );
    env.definitions
        .package_caches(closure.scope_path.package_id())?
        .function_bodies
        .insert_or_keep(fn_definition.fn_scope_path().clone(), body);

    // Replace closure expression with struct constructor that stores captures in the closure struct.
    let constructor_fields = captures
        .iter()
        .map(|(local_id, (mode, _field))| {
            let local_value = Expression {
                kind: LocalBindingValueExpression {
                    local_id: local_id.clone(),
                    span: expr.span.clone(),
                }
                .into(),
                type_: local_type(local_id)?,
                span: expr.span.clone(),
            };
            let field_value = match mode {
                CaptureMode::Ref => Expression::new_reference(local_value, false),
                CaptureMode::RefMut => Expression::new_reference(local_value, true),
                CaptureMode::Move => local_value,
            };
            Ok(FieldValue {
                value: Box::new(field_value),
                member: syn::Member::Named(local_id.ident().clone()),
                span: expr.span.clone(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    expr.kind = ExpressionKind::StructOrVariant(StructOrVariantExpression {
        definition: struct_definition.clone().into(),
        fields: constructor_fields,
        rest: None,
        path_span: closure.spans.or1_token.span.clone(),
        span: closure.spans.full.clone(),
    });
    expr.type_ = closure_struct_type.into();
    Ok(())
}

fn self_arg_type(closure_struct_type: &StructType, closure_kind: ClosureKind) -> Type {
    let closure_struct_type = Type::from(closure_struct_type.clone());
    match closure_kind {
        ClosureKind::Fn => Type::new_ref(closure_struct_type),
        ClosureKind::FnMut => Type::new_ref_mut(closure_struct_type),
        ClosureKind::FnOnce => closure_struct_type,
    }
}

/// The desugared closure a redirect function forwards to.
struct DesugaredClosure<'a> {
    expression: &'a ClosureExpression,
    argument_types: &'a [Type],
    struct_type: &'a StructType,
    return_type: &'a Type,
    /// The `Fn`/`FnMut`/`FnOnce` the closure itself implements, which is the one
    /// `fn_definition` belongs to.
    kind: ClosureKind,
    fn_definition: &'a FunctionDefinition,
}

fn create_closure_redirect_fn(
    real: &DesugaredClosure<'_>,
    redirect_from_kind: ClosureKind,
    env: ClosureEnv<'_>,
) -> Result<FunctionDefinition> {
    let DesugaredClosure {
        expression: closure,
        argument_types,
        struct_type: closure_struct_type,
        return_type: closure_return_type,
        kind: real_closure_kind,
        fn_definition: real_fn_definition,
    } = *real;
    let fn_definition = FunctionDefinition::new_closure(
        closure_struct_type,
        redirect_from_kind,
        &closure.spans,
        argument_types.to_vec(),
        closure_return_type.clone(),
        EnclosingGenerics {
            params: env.all_params.clone(),
            knowns: env.knowns.clone(),
        },
        env.definitions,
    )?;

    let self_ident = Ident::new("self", closure.spans.or1_token.span.clone());
    let self_local_id = LocalId::new(self_ident.clone());
    let self_arg_type = self_arg_type(closure_struct_type, redirect_from_kind);
    let self_local = create_self_local(
        env.definitions,
        self_ident,
        self_local_id.clone(),
        self_arg_type.clone(),
        closure.spans.or1_token.span.clone(),
    );
    let mut closure_locals = IndexMap::new();
    closure_locals.insert(self_local_id.clone(), self_arg_type.clone());

    let self_value_expr = Expression {
        kind: LocalBindingValueExpression {
            local_id: self_local_id.clone(),
            span: closure.spans.or1_token.span.clone(),
        }
        .into(),
        type_: self_arg_type.clone(),
        span: closure.spans.or1_token.span.clone(),
    };
    let new_self_arg = match (redirect_from_kind, real_closure_kind) {
        (ClosureKind::FnMut, ClosureKind::Fn) => {
            let new_self_arg_type = Type::new_ref(
                self_arg_type
                    .as_ref_type()
                    .context(ErrorLevel::Detailed, "expected ref in self arg type")?
                    .target()
                    .clone(),
            );
            Expression {
                kind: ExpressionKind::Cast(CastExpression {
                    base: Box::new(self_value_expr),
                    destination_type: new_self_arg_type.clone(),
                    action: Some(CastAction::Bits),
                    destination_type_span: closure.spans.or1_token.span.clone(),
                    as_span: closure.spans.or1_token.span.clone(),
                    span: closure.spans.or1_token.span.clone(),
                }),
                type_: new_self_arg_type,
                span: closure.spans.or1_token.span.clone(),
            }
        }
        (ClosureKind::FnOnce, ClosureKind::Fn) => Expression::new_reference(self_value_expr, false),
        (ClosureKind::FnOnce, ClosureKind::FnMut) => {
            Expression::new_reference(self_value_expr, true)
        }
        _ => bail!(
            ErrorLevel::Detailed,
            "invalid closure redirect from {redirect_from_kind:?} to {real_closure_kind:?}"
        ),
    };
    let mut call_args = vec![new_self_arg];

    // Each argument is forwarded whole: destructuring it is the real closure's business.
    let mut arg_locals = Vec::new();
    for (pos, (argument, argument_type)) in closure.arguments.iter().zip(argument_types).enumerate()
    {
        let span = argument.syn_repr.span().clone().into_owned();
        let ident = Ident::new(&format!("arg{pos}"), span.clone());
        let local_id = LocalId::new(ident.clone());
        closure_locals.insert(local_id.clone(), argument_type.clone());
        arg_locals.push(create_argument_local(
            env.definitions,
            ident,
            local_id.clone(),
            argument_type.clone(),
            // Adjust index for `self` argument.
            pos + 1,
            span.clone(),
        ));
        call_args.push(Expression {
            kind: ExpressionKind::LocalBindingValue(LocalBindingValueExpression {
                local_id,
                span: span.clone(),
            }),
            type_: argument_type.clone(),
            span,
        });
    }

    let redirect_call = Expression {
        kind: ExpressionKind::Call(CallExpression {
            callable: Box::new(Expression {
                kind: ExpressionKind::FunctionPointer(FunctionPointerExpression {
                    definition: real_fn_definition.clone(),
                    method: None,
                    span: closure.spans.or1_token.span.clone(),
                }),
                type_: real_fn_definition.fn_type().clone().into(),
                span: closure.spans.or1_token.span.clone(),
            }),
            arguments: call_args,
            operation_span: closure.spans.or1_token.span.clone(),
            // The receiver is this redirect's own `self`, not something a caller wrote.
            has_implicit_receiver: true,
            span: closure.spans.or1_token.span.clone(),
        }),
        type_: closure_return_type.clone(),
        span: closure.spans.or1_token.span.clone(),
    };

    let body = FunctionBody::new(
        closure_locals,
        closure_return_type.clone(),
        Block {
            close_brace: closure.body.span.clone(),
            statements: once(self_local)
                .chain(arg_locals.iter().cloned())
                .map(Box::new)
                .map(Statement::Local)
                .chain(once(Statement::Expr(Box::new(redirect_call), None)))
                .collect(),
        },
        env.knowns.clone(),
        closure.spans.clone().into(),
    );
    env.definitions
        .package_caches(closure.scope_path.package_id())?
        .function_bodies
        .insert_or_keep(fn_definition.fn_scope_path().clone(), body);

    Ok(fn_definition)
}

pub fn desugar_closures(
    context: &mut AnalysisContext<'_>,
    block_or_expr: &mut BlockOrExpression,
) -> Result<()> {
    desugar_closure_exprs(context, block_or_expr.node_mut())?;
    promote_closure_calls(context, block_or_expr.node_mut())
}

/// Both passes over a single expression, used for a closure's body before it is moved out of
/// the tree. See the call site in [`desugar_closure`].
fn desugar_closures_in_expr(
    context: &mut AnalysisContext<'_>,
    expr: &mut Expression,
) -> Result<()> {
    desugar_closure_exprs(context, NodeMut::Expression(expr))?;
    promote_closure_calls(context, NodeMut::Expression(expr))
}

/// Replace every closure expression with the constructor of its capture struct.
fn desugar_closure_exprs(context: &mut AnalysisContext<'_>, node: NodeMut<'_>) -> Result<()> {
    visit_mut(node, &mut |node| {
        if let NodeMut::Expression(expr) = node {
            desugar_closure(context, expr)
        } else {
            Ok(())
        }
    })
}

/// Replace closure callables with function pointer callables.
fn promote_closure_calls(context: &mut AnalysisContext<'_>, node: NodeMut<'_>) -> Result<()> {
    visit_mut(node, &mut |node| {
        let NodeMut::Expression(expr) = node else {
            return Ok(());
        };
        let ExpressionKind::Call(call) = &mut expr.kind else {
            return Ok(());
        };
        let callable_type = substituted_type(context, &call.callable.type_)?;
        promote_closure_call(context.definitions, call, &callable_type)
    })
}

/// Replace every closure expression in `tree` by the constructor of the struct `plans`
/// has for it, and every call of a closure by the call of the function it stands for. The
/// types in the tree have to be final.
pub fn install_closures(
    env: ClosureEnv<'_>,
    tree: &mut BlockOrExpression,
    plans: &IndexMap<ScopePath, ClosurePlan>,
    local_type: &dyn Fn(&LocalId) -> Result<Type>,
) -> Result<()> {
    visit_mut(tree.node_mut(), &mut |node| {
        let NodeMut::Expression(expr) = node else {
            return Ok(());
        };
        let ExpressionKind::Call(call) = &mut expr.kind else {
            return Ok(());
        };
        let callable_type = call.callable.type_.clone();
        promote_closure_call(env.definitions, call, &callable_type)
    })?;
    install_closure_exprs(env, tree.node_mut(), plans, local_type)
}

fn install_closure_exprs(
    env: ClosureEnv<'_>,
    node: NodeMut<'_>,
    plans: &IndexMap<ScopePath, ClosurePlan>,
    local_type: &dyn Fn(&LocalId) -> Result<Type>,
) -> Result<()> {
    visit_mut(node, &mut |node| {
        let NodeMut::Expression(expr) = node else {
            return Ok(());
        };
        let ExpressionKind::Closure(closure) = &mut expr.kind else {
            return Ok(());
        };
        // Innermost first: the body is moved out of the tree with the closures in it
        // already replaced.
        install_closure_exprs(
            env,
            NodeMut::Expression(&mut closure.body),
            plans,
            local_type,
        )?;
        let plan = plans
            .get(&closure.scope_path)
            .context(ErrorLevel::Detailed, "closure without a plan")?;
        install_closure(env, expr, plan, local_type)
    })
}

/// If `call` calls a closure, make it the call of the function that implements the `Fn`
/// trait of the closure's kind. `callable_type` is the type of what is called.
fn promote_closure_call(
    definitions: Definitions<'_>,
    call: &mut CallExpression,
    callable_type: &Type,
) -> Result<()> {
    let Some(closure_scope_path) = closure_scope_path(callable_type) else {
        return Ok(());
    };
    let resolved = definitions
        .package_caches(closure_scope_path.package_id())?
        .resolved_closures
        .lock()
        .get(&ClosureType::new(closure_scope_path.clone()))
        .cloned();
    // The closure has not been desugared yet, which means its own types are not all
    // known. Leaving the call alone lets whatever stopped the closure be reported
    // against the closure, instead of being masked here.
    let Some(resolved) = resolved else {
        return Ok(());
    };
    let main_closure_fn = match resolved.kind {
        ClosureKind::Fn => resolved
            .fn_
            .clone()
            .context(ErrorLevel::Detailed, "missing main closure fn")?,
        ClosureKind::FnMut => resolved
            .fn_mut
            .clone()
            .context(ErrorLevel::Detailed, "missing main closure fn")?,
        ClosureKind::FnOnce => resolved.fn_once.clone(),
    };
    let new_callable = Expression {
        type_: main_closure_fn.fn_type().clone().into(),
        kind: FunctionPointerExpression::new(main_closure_fn, &call.callable.span).into(),
        span: call.callable.span.clone(),
    };

    let mut old_callable = mem::replace(&mut *call.callable, new_callable);
    old_callable.type_ = resolved.struct_definition.as_type().into();
    let receiver_arg = match resolved.kind {
        ClosureKind::Fn => Expression::new_reference(old_callable, false),
        ClosureKind::FnMut => Expression::new_reference(old_callable, true),
        ClosureKind::FnOnce => old_callable,
    };
    call.arguments.insert(0, receiver_arg);
    // The caller wrote `c(..)`, not `Closure::call(&c, ..)`, so the receiver must not be
    // counted when the argument count is reported back to them.
    call.has_implicit_receiver = true;
    Ok(())
}

/// Report any closure the resolution loop never managed to desugar.
///
/// Lowering has nothing to say about one of these but that it should not be there, so the
/// closure is named here instead, where its span is still at hand. Only worth calling once
/// the loop has given up and nothing else failed -- otherwise whatever stopped the
/// desugaring is already the error being reported.
pub fn report_undesugared_closures(block_or_expr: &BlockOrExpression) -> Result<()> {
    let mut result = Ok(());
    visit(block_or_expr.node(), &mut |node| {
        let Node::Expression(expr) = node else {
            return Ok(());
        };
        let ExpressionKind::Closure(closure) = &expr.kind else {
            return Ok(());
        };
        if result.is_ok() {
            result = Err(Error::new(
                ErrorId::CannotInferType,
                &closure.spans.full,
                "cannot infer the types of this closure",
                "unknown type",
                ErrorLevel::Detailed,
            ));
        }
        Ok(())
    })?;
    result
}

/// The scope path of the closure `type_` denotes, in either of the two forms a closure type
/// takes: [`Type::Closure`] before desugaring and the capture struct after it.
fn closure_scope_path(type_: &Type) -> Option<&ScopePath> {
    match type_ {
        Type::Closure(closure_type) => Some(closure_type.closure_scope_path()),
        Type::Struct(struct_type) if struct_type.is_closure() => {
            Some(struct_type.struct_scope_path())
        }
        _ => None,
    }
}

/// The type `type_` will hold once this iteration's substitutions are applied.
///
/// An expression's `type_` lags the inference state: a callable reading a local still carries
/// the inference variable the closure type was equalized with, because the local itself only
/// catches up at the start of the next iteration. Matching on the field as written would
/// therefore miss every closure desugared during this iteration.
fn substituted_type(context: &AnalysisContext<'_>, type_: &Type) -> Result<Type> {
    let type_ =
        type_.substitute_params(context.substitution(context.current_type_substitutions))?;
    type_.substitute_params(context.substitution(context.new_type_substitutions))
}

#[derive(Debug, Default)]
pub struct Captures {
    // For now, we only support capturing whole locals, not projections.
    items: IndexMap<LocalId, CaptureMode>,
}

impl Captures {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, local_id: LocalId, mode: CaptureMode) {
        match self.items.entry(local_id) {
            Entry::Occupied(mut entry) => {
                let value = entry.get_mut();
                *value = max(*value, mode);
            }
            Entry::Vacant(entry) => {
                entry.insert(mode);
            }
        }
    }

    pub fn extend(&mut self, other: Captures) {
        for (local_id, mode) in other.items {
            self.add(local_id, mode);
        }
    }

    #[allow(dead_code)]
    pub fn items(&self) -> &IndexMap<LocalId, CaptureMode> {
        &self.items
    }

    pub fn into_items(self) -> IndexMap<LocalId, CaptureMode> {
        self.items
    }
}

/// How the closure has to hold each local it reads, for every local read anywhere in `node`.
///
/// Not a plain traversal: the arms below stop at a place expression and record the way the
/// closure needs to hold it, rather than descending to the local and reading it by value.
/// Everything else hands its children to [`visit_children`], so the walk cannot drift out of
/// step with the shape of the tree.
fn node_captures(
    node: Node<'_>,
    env: ClosureEnv<'_>,
    types: &CaptureTypes<'_>,
) -> Result<Captures> {
    let mut captures = Captures::new();
    if let Node::Expression(expr) = node {
        let read_mode = |type_: &Type| -> Result<CaptureMode> {
            let type_ = (types.resolve)(type_)?;
            Ok(if env.definitions.is_copy(&type_, env.knowns) {
                CaptureMode::Ref
            } else {
                CaptureMode::Move
            })
        };
        match &expr.kind {
            ExpressionKind::LocalBindingValue(local) => {
                captures.add(local.local_id.clone(), read_mode(&expr.type_)?);
                return Ok(captures);
            }
            ExpressionKind::FieldAccess(field_access) => {
                let mode = read_mode(&expr.type_)?;
                return place_captures(&field_access.base, mode, env, types);
            }
            ExpressionKind::Reference(reference) => {
                let mode = if reference.is_mutable {
                    CaptureMode::RefMut
                } else {
                    CaptureMode::Ref
                };
                return place_captures(&reference.base, mode, env, types);
            }
            ExpressionKind::Unary(unary) => {
                if matches!(unary.op, syn::UnOp::Deref(_)) {
                    // A box owns what it points at, so reading `*b` is reading a part of
                    // `b`, the same as reading a field: a value that is not `Copy` moves
                    // out of it. Reading through a reference needs the reference and
                    // nothing more, so hold the place it names by shared reference instead
                    // of moving it out of the caller.
                    let base_type = (types.resolve)(&unary.base.type_)?;
                    let mode = if base_type.box_target().is_some() {
                        read_mode(&expr.type_)?
                    } else {
                        CaptureMode::Ref
                    };
                    return place_captures(&unary.base, mode, env, types);
                }
            }
            ExpressionKind::Assign(assign) => {
                // The left-hand side is written through, so its place is held mutably. The
                // right-hand side, and whatever the left evaluates on the way to its place,
                // are ordinary reads.
                captures.extend(place_captures(
                    &assign.left,
                    CaptureMode::RefMut,
                    env,
                    types,
                )?);
                captures.extend(node_captures(Node::Expression(&assign.right), env, types)?);
                return Ok(captures);
            }
            ExpressionKind::Closure(closure) => {
                // A closure in the closure holds what it captures from the moment it is
                // made: a reference borrows the local, and a value is read out of it.
                if let Some(nested) = (types.nested)(&closure.scope_path) {
                    for (local, mode, field_type) in nested {
                        let mode = match mode {
                            CaptureMode::Ref | CaptureMode::RefMut => mode,
                            CaptureMode::Move => read_mode(&field_type)?,
                        };
                        captures.add(local, mode);
                    }
                    return Ok(captures);
                }
            }
            _ => {}
        }
    }
    visit_direct_children(node, &mut |child| {
        captures.extend(node_captures(child, env, types)?);
        Ok(())
    })?;
    Ok(captures)
}

/// Captures of a place expression the closure needs to hold with `mode`.
///
/// Anything the place only evaluates on the way (e.g. an index or the reference a deref goes through)
/// is captured like any other expression.
fn place_captures(
    expr: &Expression,
    mode: CaptureMode,
    env: ClosureEnv<'_>,
    types: &CaptureTypes<'_>,
) -> Result<Captures> {
    let mut captures = Captures::new();
    match &expr.kind {
        ExpressionKind::LocalBindingValue(local) => captures.add(local.local_id.clone(), mode),
        ExpressionKind::FieldAccess(expr) => {
            return place_captures(&expr.base, mode, env, types);
        }
        ExpressionKind::Group(expr) => {
            return place_captures(&expr.inner, mode, env, types);
        }
        ExpressionKind::Parenthesized(expr) => {
            return place_captures(&expr.inner, mode, env, types);
        }
        // The reference stays a reference: it is read, and the pointee is what `mode` applies
        // to, which is not a local of the enclosing body.
        ExpressionKind::Unary(unary) if matches!(unary.op, syn::UnOp::Deref(_)) => {
            return place_captures(&unary.base, mode, env, types);
        }
        ExpressionKind::Index(index) => {
            captures.extend(place_captures(&index.base, mode, env, types)?);
            captures.extend(node_captures(Node::Expression(&index.index), env, types)?);
        }
        // E.g. a call's return value. Whatever it reads is still captured.
        _ => return node_captures(Node::Expression(expr), env, types),
    }
    Ok(captures)
}

fn expr_captures(
    expr: &Expression,
    env: ClosureEnv<'_>,
    types: &CaptureTypes<'_>,
) -> Result<Captures> {
    node_captures(Node::Expression(expr), env, types)
}
