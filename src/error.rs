use {
    crate::{source::Source, span::SpanExt},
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorId {
    SyntaxError,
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
    ExpectedFunction,
    ExpectedTrait,
    ExpectedType,
    InvalidLiteral,
    MissingOperatorTraitImplementation,
    BorrowFailed,
    BorrowAfterDrop,
    MoveFailed,
    DerefMutFailed,
    NoSuchField,
    FieldsKindMismatch,
    DuplicateField,
    MissingField,
    ExpectedValue,
    ExpectedItem,
    ExpectedModule,
    ExpectedEnumVariant,
    ExpectedStructVariantOrUnion,
    UnresolvedImport,
    InvalidMain,
    InvalidLiteralSuffix,
    BreakOutsideLoop,
    ContinueOutsideLoop,
    NonExhaustivePatterns,
    BreakWithoutLabelInCondition,
    ContinueWithoutLabelInCondition,
    ReturnOutsideFn,
    UnnamedConst,
    IncorrectVisibility,
    VisibilityNotAncestorModule,
    UnnamedImport,
    ExternPreludeImport,
    ExternPreludeGlobImport,
    InvalidGlobImportBase,
    AmbiguousGlobImport,
}

#[derive(Debug)]
struct ErrorDetail {
    source: Option<Source>,
    range: Range<usize>,
    message: String,
}

pub struct Error {
    id: ErrorId,
    message: String,
    source: Option<Source>,
    range: Range<usize>,
    details: Vec<ErrorDetail>,
    notes: Vec<String>,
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
            notes: Vec::new(),
        })
    }

    pub fn single(
        id: ErrorId,
        span: &impl Spanned,
        message: String,
        detail_message: String,
    ) -> Error {
        Self::new(id, span, message).with_detail(span, detail_message)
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

    /// Add a note to the error.
    ///
    /// Detail is a message attached to a code span. Every error must have at least one detail.
    #[must_use]
    pub fn with_note(mut self, note: impl Display) -> Self {
        self.notes.push(note.to_string());
        self
    }

    pub fn id(&self) -> ErrorId {
        self.id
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
        let mut report = ariadne::Report::build(ReportKind::Error, (id.clone(), range))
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
                Label::new((id, range)).with_message(&detail.message)
            }));
        for note in &self.notes {
            report.add_note(note);
        }
        let report = report.finish();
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

pub fn unsupported(span: &impl Spanned, what: &str) -> Error {
    Error::single(
        ErrorId::Unsupported,
        span,
        format!("unsupported {what}"),
        "unsupported".into(),
    )
}

#[derive(Debug, Default, thiserror::Error)]
pub struct Errors(pub Vec<Error>);

impl Errors {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    pub fn push(&mut self, error: Error) {
        self.0.push(error);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn extend(&mut self, errors: Errors) {
        self.0.extend(errors.0);
    }
}

impl Display for Errors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0.len() == 1 {
            write!(f, "{}", self.0[0])?;
        } else {
            for error in &self.0 {
                writeln!(f, "{error}")?;
            }
        }
        Ok(())
    }
}
