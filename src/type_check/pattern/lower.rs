//! Lowering patterns. See [`crate::analysis::lower`] for the rules this follows.

use {
    super::{Pattern, PatternKind},
    crate::{
        error::{ErrorLevel, Result},
        execution::{self, Place, Rvalue},
        type_::Type,
        type_check::{LocalId, lower::LoweringContext},
    },
    proc_macro2::Span,
};

impl Pattern {
    /// Prepare this pattern for the executable representation.
    ///
    /// The only work is materializing the values a `const`, literal or range pattern
    /// compares against: each becomes an ordinary local, assigned before the match. That is the same
    /// rule the rest of lowering follows -- every value has a place -- and it means matching
    /// is a comparison rather than an evaluation, so nothing needs scratch memory.
    ///
    /// Constants of every arm are computed before the match, whichever arm ends up matching.
    /// A constant is pure, so this costs work rather than meaning.
    pub fn lower(
        &self,
        ctx: &mut LoweringContext,
        out: &mut Vec<execution::Statement>,
    ) -> Result<Self> {
        let mut pattern = self.clone();
        pattern.try_for_each_pattern_mut(&mut |pattern| {
            let span = pattern.syn_repr.span().into_owned();
            match &mut pattern.kind {
                PatternKind::Literal(pattern) => {
                    pattern.value = Some(materialize(
                        ctx,
                        out,
                        pattern.literal.type_.clone(),
                        Rvalue::Literal(pattern.literal.syn_repr.clone()),
                        span,
                    ));
                }
                PatternKind::Const(pattern) => {
                    pattern.value = Some(materialize(
                        ctx,
                        out,
                        pattern.const_definition.type_().clone(),
                        Rvalue::Const(pattern.const_definition.clone()),
                        span,
                    ));
                }
                PatternKind::Range(pattern) => {
                    for bound in pattern.bounds_mut() {
                        let (type_, value) = bound.rvalue();
                        // The type may have been settled only after the pattern was
                        // checked.
                        bound.ensure_sign_fits(&type_, ErrorLevel::Detailed)?;
                        bound.value = Some(materialize(ctx, out, type_, value, bound.span.clone()));
                    }
                }
                _ => {}
            }
            Ok(())
        })?;
        Ok(pattern)
    }
}

impl Pattern {
    /// The locals holding the values this pattern compares against, in tree order.
    ///
    /// Empty before lowering. Used to show the connection between a pattern and the
    /// assignments that precede it, which is otherwise invisible in the rendered body.
    pub fn compared_values(&self) -> Vec<LocalId> {
        let mut locals = Vec::new();
        self.for_each_pattern(&mut |pattern| match &pattern.kind {
            PatternKind::Literal(pattern) => locals.extend(pattern.value.clone()),
            PatternKind::Const(pattern) => locals.extend(pattern.value.clone()),
            PatternKind::Range(pattern) => {
                locals.extend(pattern.bounds().filter_map(|bound| bound.value.clone()))
            }
            _ => {}
        });
        locals
    }
}

/// Give `value` a local of its own, assigned where the pattern is lowered.
fn materialize(
    ctx: &mut LoweringContext,
    out: &mut Vec<execution::Statement>,
    type_: Type,
    value: Rvalue,
    span: Span,
) -> LocalId {
    let local = ctx.new_temp(span.clone(), type_);
    out.push(execution::Statement::Assign {
        place: Place::local(local.clone()),
        value,
        span,
    });
    local
}
