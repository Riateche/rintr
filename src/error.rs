use {
    crate::{source::Source, span::SpanExt, type_::Type},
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
    source: Option<Source>,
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
    pub fn with_span(self, span: Span) -> Error {
        Error {
            kind: self,
            source: span.source(),
            range: span.byte_range(),
        }
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut msg = Vec::new();

        let (id, content, range) = if let Some(source) = &self.source {
            (
                source.id().to_string(),
                source.content(),
                self.range.clone(),
            )
        } else {
            ("<missing span source info>".into(), "", 0..0)
        };

        ariadne::Report::build(ReportKind::Error, (&id, range))
            .with_label(Label::new((&id, self.range.clone())).with_message(&self.kind))
            .finish()
            .write_for_stdout((&id, ariadne::Source::from(content)), &mut msg)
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
