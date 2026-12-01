//! The rules of the [single-pass checker](crate::type_check::check) for patterns.

use {
    super::{
        BindingMode, Pattern, PatternKind, is_undetermined, pattern_form_mismatch,
        range::RangeBoundKind,
    },
    crate::{
        Context, Error, ErrorId, Result, bail,
        infer::VarOrigin,
        type_::{NumericType, RefType, TupleType, Type},
        type_check::check::Checker,
    },
};

impl Pattern {
    /// Check the pattern against `expected`, the type of the value it is matched with,
    /// and give every binding in it its type.
    ///
    /// The pattern is checked from the outside in: the type of what a pattern is matched
    /// with is known before the patterns inside it are looked at. `mode` is the binding
    /// mode a binding takes when it does not say `ref` or `mut` itself.
    pub fn check(
        &mut self,
        checker: &mut Checker<'_>,
        expected: &Type,
        mode: BindingMode,
    ) -> Result<()> {
        let span = self.syn_repr.span().into_owned();
        self.type_ = expected.clone();

        // A pattern that says what a value is made of looks through the references it is
        // matched with, and what it binds is then borrowed rather than moved. That only
        // happens for a type that is known to be a reference at this point: one that is
        // not known yet is taken to be what the pattern looks like.
        let mut matched = expected.clone();
        let mut mode = mode;
        self.peeled_steps.clear();
        if self.kind.peels_references() {
            matched = checker.resolve_if_possible(&matched)?;
            while let Type::Ref(reference) = &matched {
                self.peeled_steps.push(reference.is_mutable());
                mode = mode.behind_reference(reference.is_mutable());
                let target = reference.target().clone();
                matched = checker.resolve_if_possible(&target)?;
            }
        }
        self.peeled_type = matched.clone();

        match &mut self.kind {
            PatternKind::Wild(_) | PatternKind::Rest(_) => Ok(()),
            PatternKind::NewBinding(pattern) => {
                let mode_here = pattern.mode_under(Some(mode)).unwrap_or(mode);
                pattern.set_mode(mode_here);
                let local_type = pattern.local_type(&matched);
                let declared = checker
                    .locals
                    .get(pattern.local_id())
                    .cloned()
                    .context(Checker::ERROR_LEVEL, "unknown local")?;
                let origin = VarOrigin::LetBinding {
                    ident: pattern.local_id().ident().clone(),
                };
                checker.table.adopt(&declared, &origin);
                checker.unify(&declared, &local_type, &span)?;
                match pattern.subpattern_mut() {
                    Some(subpattern) => subpattern.check(checker, &matched, mode),
                    None => Ok(()),
                }
            }
            PatternKind::Literal(pattern) => {
                let literal_type = pattern.literal.type_.clone();
                checker
                    .table
                    .adopt(&literal_type, &VarOrigin::Literal { span: span.clone() });
                checker.unify(&matched, &literal_type, &span)
            }
            PatternKind::Const(pattern) => {
                let const_type = checker.import(
                    pattern.const_definition.type_(),
                    &VarOrigin::Expression { span: span.clone() },
                    &span,
                );
                checker.unify(&matched, &const_type, &span)
            }
            PatternKind::Or(pattern) => {
                for case in &mut pattern.cases {
                    case.check(checker, &matched, mode)?;
                }
                Ok(())
            }
            PatternKind::Parenthesized(pattern) => pattern.inner.check(checker, &matched, mode),
            PatternKind::Range(pattern) => {
                for bound in pattern.bounds_mut() {
                    let bound_type = match &bound.kind {
                        RangeBoundKind::Literal(literal) => {
                            let origin = VarOrigin::Literal {
                                span: bound.span.clone(),
                            };
                            checker.table.adopt(&literal.type_, &origin);
                            literal.type_.clone()
                        }
                        RangeBoundKind::Const(definition) => {
                            let origin = VarOrigin::Expression {
                                span: bound.span.clone(),
                            };
                            checker.import(definition.type_(), &origin, &bound.span)
                        }
                    };
                    checker.unify(&matched, &bound_type, &bound.span)?;
                }
                // Only the numbers and `char` have an order a range can be taken of.
                let matched = checker.resolve_if_possible(&matched)?;
                for bound in pattern.bounds() {
                    bound.ensure_sign_fits(&matched, Checker::ERROR_LEVEL)?;
                }
                let is_ordered = match &matched {
                    Type::Numeric(numeric) => !matches!(numeric, NumericType::Bool),
                    _ => is_undetermined(&matched),
                };
                if !is_ordered {
                    bail!(pattern_form_mismatch(
                        "a range pattern",
                        &matched,
                        &span,
                        Checker::ERROR_LEVEL
                    ));
                }
                Ok(())
            }
            PatternKind::Reference(pattern) => {
                let is_mutable = pattern.syn_repr.mutability.is_some();
                let matched = checker.resolve_if_possible(&matched)?;
                let target = match &matched {
                    Type::Ref(reference) if reference.is_mutable() == is_mutable => {
                        reference.target().clone()
                    }
                    _ => {
                        // Either nothing is known about the type yet, and then it is the
                        // reference the pattern says it is, or it is not such a reference.
                        let target = checker.fresh_type(&span);
                        let reference = RefType::new(target.clone(), is_mutable).into();
                        checker.unify(&matched, &reference, &span)?;
                        target
                    }
                };
                pattern.inner.check(checker, &target, BindingMode::Move)
            }
            PatternKind::Tuple(pattern) => {
                let fields = match &matched {
                    Type::Tuple(tuple) => {
                        if tuple.fields().len() != pattern.fields.len() {
                            bail!(Error::new(
                                ErrorId::TypeMismatch,
                                &span,
                                format!(
                                    "type mismatch: expected a tuple with {} elements, \
                                     provided a tuple pattern with {} elements",
                                    tuple.fields().len(),
                                    pattern.fields.len()
                                ),
                                "type mismatch",
                                Checker::ERROR_LEVEL,
                            ));
                        }
                        tuple.fields().to_vec()
                    }
                    Type::Unknown(_) => {
                        let fields: Vec<Type> = pattern
                            .fields
                            .iter()
                            .map(|field| checker.fresh_type(&field.syn_repr.span()))
                            .collect();
                        let tuple = TupleType::new(fields.clone()).into();
                        checker.unify(&matched, &tuple, &span)?;
                        fields
                    }
                    _ => bail!(pattern_form_mismatch(
                        "a tuple pattern",
                        &checker.table.resolve(&matched),
                        &pattern.syn_repr,
                        Checker::ERROR_LEVEL,
                    )),
                };
                for (field, field_type) in pattern.fields.iter_mut().zip(&fields) {
                    field.check(checker, field_type, mode)?;
                }
                Ok(())
            }
            PatternKind::StructOrVariant(pattern) => {
                // The type comes first, so that the generic arguments of the struct or
                // enum are known when the fields are looked at.
                let pattern_type = checker.import(
                    &pattern.definition.as_type(),
                    &VarOrigin::Expression { span: span.clone() },
                    &span,
                );
                checker.unify(&matched, &pattern_type, &span)?;
                for field in pattern.fields.fields_mut() {
                    let field_span = field.syn_repr.span().into_owned();
                    let field_type = checker.import(
                        field.field_definition.type_(),
                        &VarOrigin::Expression {
                            span: field_span.clone(),
                        },
                        &field_span,
                    );
                    field.pattern.check(checker, &field_type, mode)?;
                }
                Ok(())
            }
            PatternKind::Slice(pattern) => pattern.check(checker, &matched, mode),
        }
    }
}
