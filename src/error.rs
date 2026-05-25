use {
    crate::{source::Source, span::SpanExt, type_::Type},
    ariadne::{Config, Label, ReportKind},
    std::{
        cell::Cell,
        fmt::{Debug, Display},
        ops::Range,
    },
    syn::spanned::Spanned,
    thiserror::Error,
};

thread_local! {
    static SUPPRESS_COLOR: Cell<bool> = const { Cell::new(false) };
}

/// Run `f` with colored error output suppressed on this thread.
///
/// Nested calls restore the previous setting on exit, so this composes safely.
pub fn suppress_color<R>(f: impl FnOnce() -> R) -> R {
    let prev = SUPPRESS_COLOR.with(|s| s.replace(true));
    let _guard = scopeguard::guard((), |_| SUPPRESS_COLOR.with(|s| s.set(prev)));
    f()
}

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
    #[error("syntax error")]
    Tokenizer,
    #[error("`{0}` in paths can only be used in start position")]
    KeywordNotAtStartOfPath(String),
    #[error("global paths cannot start with `{0}`")]
    KeywordInGlobalPath(String),
    #[error("path must contain at least one segment")]
    EmptyPath,
    #[error("too many leading `super` keywords")]
    TooManySuperInPath,
    #[error("cannot find `{name}` in `{scope}`")]
    UnresolvedNameInPath { scope: String, name: String },
    #[error("{name} already exists in `{scope}`")]
    DuplicateName { scope: String, name: String },
    #[error("the name `{name}` is defined multiple times")]
    DuplicateName2 { name: String },
    #[error("expected expression, provided {provided}")]
    ExpectedExpression { provided: String },
    #[error("expected function, found {found}")]
    ExpectedFunction { found: String },
    #[error("{0}")]
    Other(String),
}

impl ErrorKind {
    pub fn with_span<SP: Spanned>(self, span: &SP) -> Error {
        let span = span.span();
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
            (source.display_file(), source.content(), self.range.clone())
        } else {
            ("<missing span source info>".into(), "", 0..0)
        };

        let color = !SUPPRESS_COLOR.with(Cell::get);
        ariadne::Report::build(ReportKind::Error, (&id, range))
            .with_config(
                Config::default()
                    .with_color(color)
                    .with_index_type(ariadne::IndexType::Byte),
            )
            .with_label(Label::new((&id, self.range.clone())).with_message(&self.kind))
            .finish()
            .write((&id, ariadne::Source::from(content)), &mut msg)
            .unwrap();

        let msg = String::from_utf8(msg).unwrap();
        for line in msg.lines() {
            writeln!(f, "{}", line.trim_end())?;
        }
        Ok(())
    }
}

impl Debug for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self)
    }
}

impl std::error::Error for Error {}
