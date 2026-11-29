use {proc_macro2::Span, syn::Ident};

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
    /// The type of the right operand of an operator, which the operator's trait is generic
    /// over.
    OperatorRhs { operator_span: Span },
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
            VarOrigin::OperatorRhs { operator_span } => Some(operator_span.clone()),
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
            VarOrigin::OperatorRhs { .. } => {
                "the type of the right operand of this operator".into()
            }
            VarOrigin::AssociatedType { projection, .. } => {
                format!("the associated type `{projection}`")
            }
            VarOrigin::Diverging { .. } => {
                "the type of this expression, which never produces a value".into()
            }
            VarOrigin::Tainted | VarOrigin::Unspecified => "a type".into(),
        }
    }

    pub fn is_tainted(&self) -> bool {
        matches!(self, VarOrigin::Tainted)
    }

    pub fn is_diverging(&self) -> bool {
        matches!(self, VarOrigin::Diverging { .. })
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
