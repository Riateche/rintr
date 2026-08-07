use {
    crate::{
        Error, ErrorId, executor::type_inference::check_type, type_::TypeHint, value::ValueBox,
    },
    proc_macro2::Span,
    syn::{Ident, spanned::Spanned},
};

#[derive(Debug, Clone, PartialEq)]
pub struct Label(Ident);

impl From<syn::Label> for Label {
    fn from(value: syn::Label) -> Self {
        Self(value.name.ident.clone())
    }
}

impl From<syn::Lifetime> for Label {
    fn from(value: syn::Lifetime) -> Self {
        Self(value.ident.clone())
    }
}

pub struct BreakRequest {
    pub span: Span,
    pub label: Option<Label>,
    pub value: Option<ValueBox>,
}

impl BreakRequest {
    pub fn break_outside_loop_error(&self) -> Error {
        Error::new_with_detailed_level(
            ErrorId::BreakOutsideLoop,
            &self.span,
            "`break` outside of a loop or labeled block",
            "cannot `break` outside of a loop or labeled block",
        )
    }
}

pub struct ContinueRequest {
    pub span: Span,
    pub label: Option<Label>,
}

impl ContinueRequest {
    pub fn continue_outside_loop_error(&self) -> Error {
        Error::new_with_detailed_level(
            ErrorId::ContinueOutsideLoop,
            &self.span,
            "`continue` outside of a loop or labeled block",
            "cannot `continue` outside of a loop or labeled block",
        )
    }
}

pub struct ReturnRequest {
    pub span: Span,
    pub value: Option<ValueBox>,
}

impl ReturnRequest {
    pub fn return_outside_fn_error(&self) -> Error {
        Error::new_with_detailed_level(
            ErrorId::ReturnOutsideFn,
            &self.span,
            "`return` statement outside of function body",
            "cannot `return` outside of a function",
        )
    }
}

pub enum ExpressionOutput {
    Value(ValueBox),
    Break(BreakRequest),
    Continue(ContinueRequest),
    Return(ReturnRequest),
}

#[macro_export]
macro_rules! pass_control_flow {
    ($value:expr) => {
        match $value {
            $crate::executor::ExpressionOutput::Value(value) => value,
            other => return Ok(other),
        }
    };
}

impl ExpressionOutput {
    pub fn unit() -> Self {
        Self::Value(ValueBox::unit())
    }

    pub fn check_type(self, type_hint: &TypeHint, expr: &impl Spanned) -> anyhow::Result<Self> {
        match self {
            ExpressionOutput::Value(value) => {
                Ok(ExpressionOutput::Value(check_type(value, type_hint, expr)?))
            }
            _ => Ok(self),
        }
    }
}
