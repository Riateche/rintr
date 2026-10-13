use {
    crate::{
        Context, Result,
        definitions::{Knowns, ParamMapping, SubstitutionContext},
        ensure,
        operators::WELL_KNOWN_TRAITS,
        scope::UnnamedScopeKind,
        scoped,
        type_::{Type, UnresolvedAssociatedType},
        type_check::{
            Pattern,
            context::AnalysisContext,
            expression::{
                Expression, ExpressionKind,
                call::CallExpression,
                local_binding_value::LocalBindingValueExpression,
                match_::{MatchArm, MatchExpression},
                return_::ReturnExpression,
            },
        },
    },
    proc_macro2::Span,
    syn::Ident,
};

/// Turn `e?` into the two-armed `match` it stands for.
///
/// The arms are built here because the shape of the desugaring depends on the `Try` trait,
/// which is not resolvable while the scoped tree is built. Their *scopes* are not: they come
/// in as `branch_scopes`, created by scope initialization alongside every other arm's, so a
/// generated arm is scoped exactly as a written one is.
#[allow(clippy::too_many_arguments)]
pub fn desugar_try_operator(
    span: &Span,
    question_span: &Span,
    base_span: &Span,
    base: &scoped::Expr,
    context: &mut AnalysisContext<'_>,
) -> Result<ExpressionKind> {
    let base = Expression::new(base, context)?;

    let try_trait = context
        .definitions
        .item_graph
        .trait_item(&WELL_KNOWN_TRAITS.try_)?
        .definition(context.definitions, context.error_level)?;
    let try_branch_method = try_trait
        .item(&Ident::new("branch", Span::call_site()))?
        .as_method()
        .context(context.error_level, "Try::branch must be a method")?;

    let output_type = Type::from(UnresolvedAssociatedType::new(
        base.type_.clone(),
        try_trait.instance().clone(),
        Ident::new("Output", Span::call_site()),
    ));

    let residual_type = Type::from(UnresolvedAssociatedType::new(
        base.type_.clone(),
        try_trait.instance().clone(),
        Ident::new("Residual", Span::call_site()),
    ));

    let control_flow = context
        .definitions
        .item_graph
        .enum_item(&WELL_KNOWN_TRAITS.control_flow)?;
    // `Try::branch` returns `ControlFlow<Self::Residual, Self::Output>`, so the enum
    // parameters are pinned to the associated types rather than left to inference.
    ensure!(
        control_flow.params().len() == 2,
        context.error_level,
        "invalid number of parameters on ControlFlow"
    );
    let mapping = ParamMapping::from_param_pairs(
        control_flow
            .params()
            .iter()
            .cloned()
            .zip([residual_type.clone().into(), output_type.clone().into()]),
    );
    let control_flow = control_flow
        .definition(context.definitions, context.error_level)?
        .substitute_params(SubstitutionContext {
            definitions: context.definitions,
            mapping: &mapping,
            // No knowns required for this substitution.
            knowns: &Knowns::EMPTY,
            error_level: context.error_level,
        })?;
    let control_flow_type = Type::from(control_flow.as_type());

    let from_residual_trait = context
        .definitions
        .item_graph
        .trait_item(&WELL_KNOWN_TRAITS.from_residual)?;
    ensure!(
        from_residual_trait.explicit_params().len() == 1,
        context.error_level,
        "invalid number of parameters on FromResidual"
    );

    let mut mapping = ParamMapping::new();
    mapping.insert_param_mapping(
        from_residual_trait.explicit_params()[0].clone(),
        residual_type.clone().into(),
    );

    let from_residual_trait = from_residual_trait
        .definition(context.definitions, context.error_level)?
        .substitute_params(SubstitutionContext {
            definitions: context.definitions,
            mapping: &mapping,
            // No knowns required for this substitution.
            knowns: &Knowns::EMPTY,
            error_level: context.error_level,
        })?;

    let from_residual_method = from_residual_trait
        .item(&Ident::new("from_residual", Span::call_site()))?
        .as_method()
        .context(
            context.error_level,
            "FromResidual::from_residual must be a method",
        )?;

    let base = CallExpression::from_method(
        try_branch_method,
        vec![base],
        span,
        question_span,
        base_span,
        false,
        None,
        context,
    )?;
    let value_local = context.create_local(Ident::new("value", Span::call_site()))?;
    let residual_local = context.create_local(Ident::new("residual", Span::call_site()))?;
    // The two arms are generated here and so are their scopes: there is no node in the
    // source for either, and analysis cannot add one to the scope tree.
    let continue_scope = context.generated_scope(UnnamedScopeKind::MatchArm);
    let break_scope = context.generated_scope(UnnamedScopeKind::MatchArm);

    let continue_arm = MatchArm {
        pattern: Pattern::new_tuple_struct_or_variant(
            control_flow
                .variant(&Ident::new("Continue", Span::call_site()))?
                .clone()
                .into(),
            vec![value_local.clone()],
            span,
            context,
        )?,
        guard: None,
        body: Box::new(Expression {
            kind: LocalBindingValueExpression {
                binding_ident: value_local,
                span: span.clone(),
            }
            .into(),
            type_: output_type.clone(),
            span: span.clone(),
        }),
        scope: continue_scope,
        span: span.clone(),
    };

    let break_arm = MatchArm {
        pattern: Pattern::new_tuple_struct_or_variant(
            control_flow
                .variant(&Ident::new("Break", Span::call_site()))?
                .clone()
                .into(),
            vec![residual_local.clone()],
            span,
            context,
        )?,
        guard: None,
        body: Box::new(Expression {
            kind: ReturnExpression {
                value: Some(Box::new(Expression {
                    kind: CallExpression::from_method(
                        from_residual_method,
                        vec![Expression {
                            kind: LocalBindingValueExpression {
                                binding_ident: residual_local,
                                span: span.clone(),
                            }
                            .into(),
                            type_: residual_type.clone(),
                            span: span.clone(),
                        }],
                        span,
                        question_span,
                        base_span,
                        false,
                        None,
                        context,
                    )?
                    .into(),
                    // `from_residual` returns `Self`; the enclosing `return` equalizes
                    // it with the return type of the function being desugared.
                    type_: Type::Unknown(context.create_unknown_type()),
                    span: span.clone(),
                })),
                span: span.clone(),
            }
            .into(),
            type_: Type::Never,
            span: span.clone(),
        }),
        scope: break_scope,
        span: span.clone(),
    };

    Ok(MatchExpression {
        base: Box::new(Expression {
            kind: base.into(),
            type_: control_flow_type,
            span: span.clone(),
        }),
        arms: vec![continue_arm, break_arm],
        span: span.clone(),
    }
    .into())
}
