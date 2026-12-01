//! The rule of the [single-pass checker](crate::type_check::check) for closures.

use {
    super::{Expression, ExpressionKind, closure::ClosureExpression},
    crate::{
        Context, Error, ErrorId, Result,
        definitions::TraitInstance,
        infer::{Predicate, VarOrigin},
        type_::{ClosureType, FnType, Type},
        type_check::{
            check::{Checker, ClosureSignature, CoercionSite, Expectation},
            label::Label,
            pattern::BindingMode,
        },
        well_known::WELL_KNOWN,
    },
    proc_macro2::Span,
    std::mem,
};

/// Whether `expression` is a closure expression, possibly in parentheses.
pub(super) fn is_closure_expression(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Closure(_) => true,
        ExpressionKind::Parenthesized(e) => is_closure_expression(&e.inner),
        ExpressionKind::Group(e) => is_closure_expression(&e.inner),
        _ => false,
    }
}

impl Checker<'_> {
    /// A closure has a type of its own. What it is called with and what it returns comes
    /// from what is written on it, then from what is expected of it, and otherwise from
    /// its body. The body is checked right here, like the rest of the code around it.
    pub(super) fn check_closure(
        &mut self,
        e: &mut ClosureExpression,
        expected: &Expectation,
    ) -> Result<Type> {
        let descriptor = self
            .closure_descriptor(&e.scope_path)
            .context(Self::ERROR_LEVEL, "missing registered closure")?
            .clone();
        let mut arguments = Vec::new();
        for (type_, pattern) in descriptor.arguments.iter().zip(&e.arguments) {
            let span = pattern.syn_repr.span().into_owned();
            arguments.push(self.import(
                type_,
                &VarOrigin::ClosureParam { span: span.clone() },
                &span,
            ));
        }
        let closure_span = e.spans.full.clone();
        let return_type = self.import(
            &descriptor.return_type,
            &VarOrigin::ClosureReturn {
                span: closure_span.clone(),
            },
            &closure_span,
        );

        // The bounds on what the closure is passed to can only say something about it once
        // the types they mention are known as far as the code before it tells.
        self.process_obligations()?;
        if let Some((expected_arguments, expected_return)) =
            self.expected_closure_signature(expected)
        {
            // Only a hint. If it does not hold, it is the bound that reports it.
            if expected_arguments.len() == arguments.len() {
                for (expected_argument, argument) in expected_arguments.iter().zip(&arguments) {
                    self.try_unify(expected_argument, argument);
                }
                if let Some(expected_return) = expected_return {
                    self.try_unify(&expected_return, &return_type);
                }
            }
        }
        self.oracle
            .register_closure(e.scope_path.clone(), arguments.clone(), return_type.clone());
        self.closures.insert(
            e.scope_path.clone(),
            ClosureSignature {
                arguments: arguments.clone(),
                return_type: return_type.clone(),
            },
        );

        // The body is code of its own: a `return` in it returns from the closure, a
        // `break` cannot leave it, and whether it diverges says nothing about the code
        // the closure is written in.
        let outer_return_type = self.return_type.replace(return_type.clone());
        let outer_break_targets = mem::take(&mut self.break_targets);
        let outer_diverges = mem::replace(&mut self.diverges, false);
        self.closure_depth += 1;
        let scope = e.scope_path.clone();
        let result = self.in_scope(&scope, |this| -> Result<()> {
            for (pattern, type_) in e.arguments.iter_mut().zip(&arguments) {
                let result = pattern.check(this, type_, BindingMode::Move);
                this.report_unless_gave_up(result)?;
            }
            this.check_coercible(&mut e.body, &return_type, CoercionSite::Other)
        });
        self.closure_depth -= 1;
        self.diverges = outer_diverges;
        self.break_targets = outer_break_targets;
        self.return_type = outer_return_type;
        result?;
        Ok(ClosureType::new(scope).into())
    }

    /// What is expected of a closure says about its parameters and about what it returns,
    /// when it says anything: the closure is passed where a type that is not known yet has
    /// to implement one of the `Fn` traits.
    fn expected_closure_signature(
        &self,
        expected: &Expectation,
    ) -> Option<(Vec<Type>, Option<Type>)> {
        let expected = match expected {
            Expectation::None => return None,
            Expectation::HasType(type_) | Expectation::Castable(type_) => {
                self.table.shallow_resolve(type_)
            }
        };
        if !expected.is_unknown() {
            return None;
        }
        // The parameters are the fields of the tuple that is the argument of the trait.
        let trait_arguments = |trait_: &TraitInstance| {
            if !WELL_KNOWN
                .traits
                .all_fn_traits
                .contains(trait_.trait_().trait_path())
            {
                return None;
            }
            let arguments = trait_.params().first()?.as_type()?;
            let Type::Tuple(tuple) = self.table.shallow_resolve(arguments) else {
                return None;
            };
            Some(tuple.fields().to_vec())
        };
        let mut arguments = None;
        let mut return_type = None;
        for obligation in self.fulfillment.pending() {
            match &obligation.predicate {
                Predicate::Trait(predicate) => {
                    if self.table.shallow_resolve(&predicate.self_type) == expected
                        && arguments.is_none()
                    {
                        arguments = trait_arguments(&predicate.trait_);
                    }
                }
                Predicate::Projection(predicate) => {
                    let projection = &predicate.projection;
                    if self.table.shallow_resolve(projection.self_type()) == expected
                        && projection.ident() == "Output"
                    {
                        if let Some(projection_arguments) = trait_arguments(projection.trait_()) {
                            arguments.get_or_insert(projection_arguments);
                            return_type = Some(predicate.value.clone());
                        }
                    }
                }
            }
        }
        Some((arguments?, return_type))
    }

    /// The type of a function that is called the way the closure `closure` is.
    pub(super) fn closure_callee(&self, closure: &ClosureType) -> Result<Type> {
        let signature = self
            .closures
            .get(closure.closure_scope_path())
            .context(Self::ERROR_LEVEL, "call of a closure that was not checked")?;
        Ok(FnType::new(signature.arguments.clone(), signature.return_type.clone()).into())
    }

    /// Whether a `break` or `continue` with this label has something to refer to.
    pub(super) fn has_jump_target(&self, label: Option<&Label>, is_continue: bool) -> bool {
        self.break_targets.iter().rev().any(|target| match label {
            Some(label) => target.label.as_ref() == Some(label),
            None => is_continue || !target.is_labeled_block,
        })
    }

    /// Report a `break` or `continue` that is written in a closure and has nothing in the
    /// closure to refer to. Outside of a closure that is for lowering to report.
    pub(super) fn reject_jump_out_of_closure(&mut self, kind: &str, id: ErrorId, span: &Span) {
        if self.closure_depth == 0 {
            return;
        }
        self.report(Error::new(
            id,
            span,
            format!("`{kind}` in a closure cannot refer to a loop or block outside of the closure"),
            format!("`{kind}` cannot escape the closure"),
            Self::ERROR_LEVEL,
        ));
    }
}
