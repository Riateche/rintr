use {
    crate::{source::Source, span::SpanExt, type_::Type},
    anyhow::Context as _,
    ariadne::{Config, FnCache, Label, ReportKind},
    core::fmt,
    std::{
        cell::Cell,
        collections::HashMap,
        fmt::{Debug, Display},
        ops::Range,
    },
    syn::spanned::Spanned,
    thiserror::Error,
    tracing::error,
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

#[expect(dead_code)]
pub enum ErrorId {
    Other,
    UnresolvedName,
    InvalidNumberOfArguments,
    TypeMismatch,
    Unsupported,
    Tokenizer,
    KeywordNotAtStartOfPath,
    KeywordInGlobalPath,
    EmptyPath,
    TooManySuperInPath,
    UnresolvedNameInPath,
    DuplicateName,
    ExpectedExpression,
}

#[derive(Debug)]
struct ErrorDetail {
    source: Option<Source>,
    range: Range<usize>,
    message: String,
}

pub struct Error {
    #[expect(dead_code)]
    id: ErrorId,
    message: String,
    source: Option<Source>,
    range: Range<usize>,
    details: Vec<ErrorDetail>,
}

/// Incomplete `Error` builder.
///
/// This type is returned by `Error::new`. Provide at least one detail to
/// convert it to a valid `Error`.
pub struct ErrorBuilder(Error);

impl ErrorBuilder {
    /// Add a detail to the error.
    ///
    /// Detail is a message attached to a code span. Every error must have at least one detail.
    #[must_use]
    pub fn with_detail(self, span: &impl Spanned, message: String) -> Error {
        self.0.with_detail(span, message)
    }
}

impl Error {
    /// Create a new error builder.
    #[must_use]
    #[expect(
        clippy::new_ret_no_self,
        reason = "we need to enforce that at least one detail is added"
    )]
    pub fn new(id: ErrorId, span: &impl Spanned, message: String) -> ErrorBuilder {
        let span = span.span();
        ErrorBuilder(Self {
            id,
            message,
            source: span.source(),
            range: span.byte_range(),
            details: Vec::new(),
        })
    }

    /// Add a detail to the error.
    ///
    /// Detail is a message attached to a code span. Every error must have at least one detail.
    #[must_use]
    pub fn with_detail(mut self, span: &impl Spanned, message: String) -> Self {
        let span = span.span();
        self.details.push(ErrorDetail {
            source: span.source(),
            range: span.byte_range(),
            message,
        });
        self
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

        let mut sources = HashMap::new();
        sources.insert(id.clone(), content);

        let color = !SUPPRESS_COLOR.with(Cell::get);
        let report = ariadne::Report::build(ReportKind::Error, (id.clone(), range))
            .with_config(
                Config::default()
                    .with_color(color)
                    .with_index_type(ariadne::IndexType::Byte),
            )
            .with_message(&self.message)
            .with_labels(self.details.iter().map(|detail| {
                let (id, content, range) = if let Some(source) = &detail.source {
                    (
                        source.display_file(),
                        source.content(),
                        detail.range.clone(),
                    )
                } else {
                    ("<missing span source info>".into(), "", 0..0)
                };
                // This can overwrite a previous entry, but that's okay because
                // they all have the same value.
                sources.insert(id.clone(), content);
                dbg!(Label::new((id, range)).with_message(&detail.message))
            }))
            .finish();
        let cache = FnCache::new(|id: &String| {
            sources
                .get(id)
                .context("missing source when formatting error")
        });
        report.write(cache, &mut msg).map_err(|err| {
            error!(?err, "error formatting failed");
            fmt::Error
        })?;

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

pub struct OldError {
    kind: OldErrorKind,
    source: Option<Source>,
    range: Range<usize>,
}

#[derive(Debug, Error)]
pub enum OldErrorKind {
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
    #[error("expected expression, provided {provided}")]
    ExpectedExpression { provided: String },
    #[error("expected function, found {found}")]
    ExpectedFunction { found: String },
    #[error("{0}")]
    Other(String),
}

impl OldErrorKind {
    pub fn with_span<SP: Spanned>(self, span: &SP) -> OldError {
        let span = span.span();
        OldError {
            kind: self,
            source: span.source(),
            range: span.byte_range(),
        }
    }
}

impl Display for OldError {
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
            .with_message(&self.kind)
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

impl Debug for OldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self)
    }
}

impl std::error::Error for OldError {}
