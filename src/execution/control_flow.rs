use {
    crate::{
        error::{Error, ErrorId, ErrorLevel},
        execution::MemoryRef,
    },
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    syn::Ident,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Label(Ident);

impl std::fmt::Display for Label {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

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

pub struct ContinueRequest {
    pub span: Span,
    pub label: Option<Label>,
}

impl ContinueRequest {
    // Superseded by the executable representation; removed with the rest of the old path.
    #[allow(dead_code)]
    pub fn continue_outside_loop_error(&self, error_level: ErrorLevel) -> Error {
        Error::new(
            ErrorId::ContinueOutsideLoop,
            &self.span,
            "`continue` outside of a loop or labeled block",
            "cannot `continue` outside of a loop or labeled block",
            error_level,
        )
    }
}

pub struct BreakRequest {
    pub span: Span,
    pub label: Option<Label>,
    pub value: Option<MemoryRef>,
}

impl BreakRequest {
    // Superseded by the executable representation; removed with the rest of the old path.
    #[allow(dead_code)]
    pub fn break_outside_loop_error(&self, error_level: ErrorLevel) -> Error {
        Error::new(
            ErrorId::BreakOutsideLoop,
            &self.span,
            "`break` outside of a loop or labeled block",
            "cannot `break` outside of a loop or labeled block",
            error_level,
        )
    }
}

pub struct ReturnRequest {
    // Superseded by `executable::Statement::Return`, which carries its own span.
    #[allow(dead_code)]
    pub span: Span,
    pub value: Option<MemoryRef>,
}

impl ReturnRequest {
    // Superseded by the executable representation; removed with the rest of the old path.
    #[allow(dead_code)]
    pub fn return_outside_fn_error(&self, error_level: ErrorLevel) -> Error {
        Error::new(
            ErrorId::ReturnOutsideFn,
            &self.span,
            "`return` statement outside of function body",
            "cannot `return` outside of a function",
            error_level,
        )
    }
}

pub enum ExpressionOutput {
    Value(MemoryRef),
    Break(BreakRequest),
    Continue(ContinueRequest),
    Return(ReturnRequest),
}

#[macro_export]
macro_rules! pass_control_flow {
    ($value:expr) => {
        match $value {
            $crate::execution::ExpressionOutput::Value(value) => value,
            other => return Ok(other),
        }
    };
}

impl ExpressionOutput {
    pub fn unit() -> Self {
        Self::Value(MemoryRef::empty())
    }
}

/// What a loop should do after one iteration of its body.
pub enum LoopOutcome {
    /// Run the body again.
    Continue,
    /// Stop, with this as the loop's output.
    Finished(ExpressionOutput),
}

/// Interpret the output of one loop-body iteration for a loop labelled `label`.
///
/// A `break`/`continue` naming a different loop is passed outwards for that loop to
/// handle.
pub fn handle_loop_iteration(output: ExpressionOutput, label: Option<&Label>) -> LoopOutcome {
    let targets_this_loop = |request_label: &Option<Label>| match request_label {
        Some(request_label) => label == Some(request_label),
        None => true,
    };
    match output {
        ExpressionOutput::Value(_) => LoopOutcome::Continue,
        ExpressionOutput::Break(request) => {
            if targets_this_loop(&request.label) {
                LoopOutcome::Finished(ExpressionOutput::Value(
                    request.value.unwrap_or_else(MemoryRef::empty),
                ))
            } else {
                LoopOutcome::Finished(ExpressionOutput::Break(request))
            }
        }
        ExpressionOutput::Continue(request) => {
            if targets_this_loop(&request.label) {
                LoopOutcome::Continue
            } else {
                LoopOutcome::Finished(ExpressionOutput::Continue(request))
            }
        }
        ExpressionOutput::Return(request) => {
            LoopOutcome::Finished(ExpressionOutput::Return(request))
        }
    }
}
