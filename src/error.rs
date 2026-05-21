use {
    crate::{source::Source, type_::Type},
    ariadne::{Label, ReportKind},
    proc_macro2::Span,
    std::{
        fmt::{Debug, Display},
        ops::Range,
    },
    thiserror::Error,
};

pub struct Error {
    kind: ErrorKind,
    source: Source,
    range: Range<usize>,
}

#[derive(Debug, Error)]
pub enum ErrorKind {
    #[error("unresolved name: {0}")]
    UnresolvedName(String),
    #[error("invalid number of arguments: expected {expected}, provided {provided}")]
    InvalidNumberOfArguments { expected: usize, provided: usize },
    #[error("type mismatch: expected {expected}, provided {provided}")]
    TypeMismatch { expected: Type, provided: Type },
    #[error("unsupported {0}")]
    Unsupported(String),
    #[error("{0}")]
    Other(String),
}

impl ErrorKind {
    pub fn with_span(self, source: Source, span: Span) -> Error {
        Error {
            kind: self,
            source,
            range: span.byte_range(),
        }
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut msg = Vec::new();
        let file_name = if let Some(path) = self.source.path() {
            path.display().to_string()
        } else {
            "<unnamed>".to_string()
        };
        ariadne::Report::build(ReportKind::Error, (file_name.clone(), self.range.clone()))
            .with_label(
                Label::new((file_name.clone(), self.range.clone())).with_message(&self.kind),
            )
            .finish()
            .write_for_stdout(
                (file_name, ariadne::Source::from(self.source.content())),
                &mut msg,
            )
            .unwrap();
        let msg = String::from_utf8(msg).unwrap();
        write!(f, "{}", msg)
    }
}

impl Debug for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self)
    }
}

impl std::error::Error for Error {}
