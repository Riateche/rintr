use {super::predicate::TraitPredicate, proc_macro2::Span, syn::Ident};

/// What an inference variable stands for and where it came from.
///
/// This is what a "type annotations needed" error talks about: a variable that is never
/// resolved is reported in terms of the thing in the source that needed a type.
#[derive(Debug, Clone)]
pub enum VarOrigin {
    /// The type of an expression.
    Expression { span: Span },
    /// The type of an unsuffixed numeric literal.
    Literal { span: Span },
    /// A `_` written where a type or a const value is expected.
    Placeholder { span: Span },
    /// A generic parameter of an item that is used without spelling the argument out, as
    /// in `Vec::new()` or `size_of()`.
    GenericParam {
        /// The parameter, as declared.
        param: Ident,
        /// The item declaring it, as an error message names it: "function `f`".
        item: String,
        /// The use of the item.
        use_span: Span,
    },
    /// The type of a variable declared by a `let` with no type annotation.
    LetBinding { ident: Ident },
    /// The type of a closure parameter with no type annotation.
    ClosureParam { span: Span },
    /// The return type of a closure that does not declare one.
    ClosureReturn { span: Span },
    /// The value of an associated type that cannot be worked out until more is known.
    AssociatedType {
        /// The projection, as written in an error message: `<T as Iterator>::Item`.
        projection: String,
        span: Span,
    },
    /// The type of an expression that never produces a value, such as `return` or a call
    /// to a function returning `!`. Nothing constrains it unless its surroundings do.
    Diverging { span: Span },
    /// Stands in for the type of something that has already been reported as an error.
    /// Leaving it unresolved is a consequence of that error, not a new one.
    Tainted,
    /// The variable was allocated outside the table and never
    /// [adopted](super::InferTable::adopt).
    Unspecified,
}

impl VarOrigin {
    /// The place in the source to point at when the variable cannot be inferred.
    pub fn span(&self) -> Option<Span> {
        match self {
            VarOrigin::Expression { span }
            | VarOrigin::Literal { span }
            | VarOrigin::Placeholder { span }
            | VarOrigin::ClosureParam { span }
            | VarOrigin::ClosureReturn { span }
            | VarOrigin::AssociatedType { span, .. }
            | VarOrigin::Diverging { span } => Some(span.clone()),
            VarOrigin::GenericParam { use_span, .. } => Some(use_span.clone()),
            VarOrigin::LetBinding { ident } => Some(ident.span().clone()),
            VarOrigin::Tainted | VarOrigin::Unspecified => None,
        }
    }

    /// What the variable stands for, phrased to follow "cannot infer".
    pub fn description(&self) -> String {
        match self {
            VarOrigin::Expression { .. } => "the type of this expression".into(),
            VarOrigin::Literal { .. } => "the type of this literal".into(),
            VarOrigin::Placeholder { .. } => "what `_` stands for".into(),
            VarOrigin::GenericParam { param, item, .. } => {
                format!("generic parameter `{param}` of {item}")
            }
            VarOrigin::LetBinding { ident } => format!("the type of `{ident}`"),
            VarOrigin::ClosureParam { .. } => "the type of this closure parameter".into(),
            VarOrigin::ClosureReturn { .. } => "the return type of this closure".into(),
            VarOrigin::AssociatedType { projection, .. } => {
                format!("the associated type `{projection}`")
            }
            VarOrigin::Diverging { .. } => {
                "the type of this expression, which never produces a value".into()
            }
            VarOrigin::Tainted | VarOrigin::Unspecified => "a type".into(),
        }
    }

    /// What to write in the source so that the variable does not have to be inferred,
    /// for the origins where one thing is the thing to write.
    pub fn hint(&self) -> Option<String> {
        match self {
            VarOrigin::LetBinding { ident } => {
                Some(format!("consider giving `{ident}` an explicit type"))
            }
            VarOrigin::GenericParam { param, .. } => Some(format!(
                "consider specifying the generic argument `{param}`"
            )),
            VarOrigin::ClosureParam { .. } => {
                Some("consider giving this closure parameter a type".into())
            }
            VarOrigin::Placeholder { .. } => Some("consider writing the type out".into()),
            VarOrigin::Expression { .. }
            | VarOrigin::Literal { .. }
            | VarOrigin::ClosureReturn { .. }
            | VarOrigin::AssociatedType { .. }
            | VarOrigin::Diverging { .. }
            | VarOrigin::Tainted
            | VarOrigin::Unspecified => None,
        }
    }

    pub fn is_tainted(&self) -> bool {
        matches!(self, VarOrigin::Tainted)
    }

    pub fn is_diverging(&self) -> bool {
        matches!(self, VarOrigin::Diverging { .. })
    }
}

/// Why an [obligation](super::Obligation) has to hold. This is what an error about one
/// that does not hold points at.
#[derive(Debug, Clone)]
pub enum ObligationCause {
    /// The code at `span` needs it as it is: an operator needs its trait, a `for` loop
    /// needs an iterator.
    Expression { span: Span },
    /// The operator at `span` needs its trait to be implemented for its operand.
    Operator {
        span: Span,
        /// The operator as it is written, when it is one that is written: `+`, `==`,
        /// `+=`, or the `-` and `!` that take one operand.
        symbol: Option<&'static str>,
        /// Whether the operator takes one operand.
        unary: bool,
        /// What the operator needs: its trait, implemented for its first operand.
        needs: Box<TraitPredicate>,
    },
    /// A bound declared by an item that is used at `use_span`.
    ItemBound {
        /// The item, as an error message names it: "function `f`".
        item: String,
        /// The bound, where the item declares it.
        bound_span: Span,
        use_span: Span,
    },
    /// A bound declared by an `impl` that was chosen to satisfy another obligation, the
    /// one `parent` is the cause of.
    ImplBound {
        /// The bound, where the `impl` declares it.
        bound_span: Span,
        parent: Box<ObligationCause>,
    },
}

impl ObligationCause {
    /// The place in the body being checked that the obligation comes from, however many
    /// `impl`s it took to get to it.
    pub fn span(&self) -> &Span {
        match self {
            ObligationCause::Expression { span } | ObligationCause::Operator { span, .. } => span,
            ObligationCause::ItemBound { use_span, .. } => use_span,
            ObligationCause::ImplBound { parent, .. } => parent.span(),
        }
    }

    /// What the code being checked needs itself, which this obligation comes from
    /// through the bounds of however many `impl`s.
    pub fn root(&self) -> &ObligationCause {
        match self {
            ObligationCause::ImplBound { parent, .. } => parent.root(),
            _ => self,
        }
    }

    /// The cause of an obligation that the `impl` chosen for this one declares at
    /// `bound_span`.
    pub fn nested(&self, bound_span: Span) -> ObligationCause {
        ObligationCause::ImplBound {
            bound_span,
            parent: Box::new(self.clone()),
        }
    }

    /// The declarations of the bounds that lead from the code being checked to this
    /// obligation, outermost first.
    pub fn bound_spans(&self) -> Vec<&Span> {
        match self {
            ObligationCause::Expression { .. } | ObligationCause::Operator { .. } => Vec::new(),
            ObligationCause::ItemBound { bound_span, .. } => vec![bound_span],
            ObligationCause::ImplBound { bound_span, parent } => {
                let mut spans = parent.bound_spans();
                spans.push(bound_span);
                spans
            }
        }
    }

    /// What an error says at each of [`Self::bound_spans`].
    pub fn bound_notes(&self) -> Vec<(&Span, String)> {
        match self {
            ObligationCause::Expression { .. } | ObligationCause::Operator { .. } => Vec::new(),
            ObligationCause::ItemBound {
                item, bound_span, ..
            } => vec![(bound_span, format!("required by this bound in {item}"))],
            ObligationCause::ImplBound { bound_span, parent } => {
                let mut notes = parent.bound_notes();
                notes.push((bound_span, "required by this bound".to_owned()));
                notes
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_what_the_variable_stands_for() {
        let span = Span::call_site();
        let origin = VarOrigin::GenericParam {
            param: Ident::new("T", span.clone()),
            item: "function `size_of`".into(),
            use_span: span.clone(),
        };
        assert_eq!(
            origin.description(),
            "generic parameter `T` of function `size_of`"
        );
        assert!(origin.span().is_some());

        let origin = VarOrigin::LetBinding {
            ident: Ident::new("x", span),
        };
        assert_eq!(origin.description(), "the type of `x`");
    }

    #[test]
    fn tainted_has_nowhere_to_point() {
        assert!(VarOrigin::Tainted.is_tainted());
        assert!(VarOrigin::Tainted.span().is_none());
    }
}
