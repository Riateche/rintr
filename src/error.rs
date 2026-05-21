use {
    crate::context::Source,
    ariadne::{Label, ReportKind},
    proc_macro2::Span,
    std::{
        fmt::{Debug, Display},
        ops::Range,
    },
    thiserror::Error,
};

//#[derive(Debug)]
pub struct Error {
    kind: ErrorKind,
    source: Source,
    range: Range<usize>,
}

// impl Error {
//     pub fn unsupported(span: Span) -> Self {
//         Self { kind, span }
//     }
// }

#[derive(Debug, Error)]
pub enum ErrorKind {
    #[error("unsupported: {0}")]
    Unsupported(String),
}

impl ErrorKind {
    // TODO: avoid expensive source clone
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
        let file_name = if let Some(path) = &self.source.path {
            path.display().to_string()
        } else {
            "<unnamed.".to_string()
        };
        ariadne::Report::build(ReportKind::Error, (file_name.clone(), self.range.clone()))
            .with_message(&self.kind)
            .with_label(
                Label::new((file_name.clone(), self.range.clone())).with_message("error location"),
            )
            .finish()
            .write_for_stdout(
                (
                    file_name,
                    ariadne::Source::from(self.source.content.clone()),
                ),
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
