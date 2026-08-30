//! Lowering patterns. See [`crate::analysis::lower`] for the rules this follows.

use {
    super::{Pattern, PatternKind},
    crate::{
        analysis::{LocalBindingIdent, lower::LoweringContext},
        error::Result,
        executable::{self, Place, Rvalue},
    },
};

impl Pattern {
    /// Prepare this pattern for the executable representation.
    ///
    /// The only work is materializing the values a `const` or literal pattern compares
    /// against: each becomes an ordinary local, assigned before the match. That is the same
    /// rule the rest of lowering follows -- every value has a place -- and it means matching
    /// is a comparison rather than an evaluation, so nothing needs scratch memory.
    ///
    /// Constants of every arm are computed before the match, whichever arm ends up matching.
    /// A constant is pure, so this costs work rather than meaning.
    pub fn lower(
        &self,
        ctx: &mut LoweringContext,
        out: &mut Vec<executable::Statement>,
    ) -> Result<Self> {
        let mut pattern = self.clone();
        pattern.try_for_each_pattern_mut(&mut |pattern| {
            let span = pattern.syn_repr.span().into_owned();
            let (type_, value) = match &pattern.kind {
                PatternKind::Literal(pattern) => (
                    pattern.literal.type_.clone(),
                    Rvalue::Literal(pattern.literal.syn_repr.clone()),
                ),
                PatternKind::Const(pattern) => (
                    pattern.const_definition.type_().clone(),
                    Rvalue::Const(pattern.const_definition.clone()),
                ),
                _ => return Ok(()),
            };

            let local = ctx.new_temp(span.clone(), type_);
            out.push(executable::Statement::Assign {
                place: Place::local(local.clone()),
                value,
                span,
            });
            match &mut pattern.kind {
                PatternKind::Literal(pattern) => pattern.value = Some(local),
                PatternKind::Const(pattern) => pattern.value = Some(local),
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
    pub fn compared_values(&self) -> Vec<LocalBindingIdent> {
        let mut locals = Vec::new();
        self.for_each_pattern(&mut |pattern| match &pattern.kind {
            PatternKind::Literal(pattern) => locals.extend(pattern.value.clone()),
            PatternKind::Const(pattern) => locals.extend(pattern.value.clone()),
            _ => {}
        });
        locals
    }
}
