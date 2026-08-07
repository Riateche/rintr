use {
    anyhow::Context as _,
    ariadne::{Config, FnCache, Label, ReportKind},
    core::fmt,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        backtrace::{Backtrace, BacktraceStatus},
        cell::Cell,
        collections::HashMap,
        fmt::{Debug, Display},
        sync::Arc,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ErrorLevel {
    /// If an error occurs, it won't be shown to the user.
    /// Any message and diagnostic generation can be skipped.
    Minimal,
    /// Error should be generated normally, but backtraces should not be captured.
    WithoutBacktrace,
    /// Error should be generated normally and backtraces should be captured (if enabled globally).
    Detailed,
}

impl ErrorLevel {
    /// Placeholder for call sites that haven't been migrated to a deliberate error level yet.
    ///
    /// Behaves like [`ErrorLevel::Detailed`], so using it preserves the pre-refactor behavior.
    /// Together with the `*_with_detailed_level` helpers, this tracks migration progress:
    /// `grep -r 'with_detailed_level\|ErrorLevel::TODO' src/`.
    // TODO: remove once every call site picks a level deliberately.
    pub const TODO: ErrorLevel = ErrorLevel::Detailed;

    pub fn backtrace_enabled(&self) -> bool {
        match self {
            ErrorLevel::Minimal | ErrorLevel::WithoutBacktrace => false,
            ErrorLevel::Detailed => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
    ExpectedStruct,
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
    PrivateItem,
    UnnamedImport,
    ExternPreludeImport,
    ExternPreludeGlobImport,
    InvalidGlobImportBase,
    AmbiguousGlobImport,
    CannotInferType,
    GenericArgumentsNotAllowed,
    InvalidNumberOfGenericArguments,
    MissingTraitImpl,
    TraitBoundNotSatisfied,
    ConflictingTraitImpl,
    PatternMismatch,
    InvalidPattern,
    NonDivergingElse,
    InvalidMonomorphization,
    InvalidCast,
    ExpectedTupleStructOrVariant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorDetail {
    id: ErrorId,
    span: Option<Span>,
    message: String,
    secondary_message: Option<String>,
    // If this is false for the first detail, it will suppress adding it as auto-detail.
    show_snippet: bool,
    level: ErrorLevel,
    #[serde(skip)]
    backtrace: Option<Arc<Backtrace>>,
}

fn capture_backtrace(level: ErrorLevel) -> Option<Arc<Backtrace>> {
    if level.backtrace_enabled() {
        Some(Arc::new(Backtrace::capture()))
    } else {
        None
    }
}

impl ErrorDetail {
    pub fn new(
        id: ErrorId,
        spanned: &impl Spanned,
        message: impl Display,
        secondary_message: Option<String>,
        level: ErrorLevel,
    ) -> Self {
        ErrorDetail {
            id,
            span: Some(spanned.span().into_owned()),
            message: message.to_string(),
            secondary_message,
            show_snippet: true,
            level,
            backtrace: capture_backtrace(level),
        }
    }

    pub fn new_with_detailed_level(
        id: ErrorId,
        spanned: &impl Spanned,
        message: impl Display,
        secondary_message: Option<String>,
    ) -> Self {
        Self::new(
            id,
            spanned,
            message,
            secondary_message,
            ErrorLevel::Detailed,
        )
    }

    pub fn new_spanless(id: ErrorId, message: impl Display, level: ErrorLevel) -> Self {
        ErrorDetail {
            id,
            span: None,
            message: message.to_string(),
            secondary_message: None,
            show_snippet: false,
            level,
            backtrace: capture_backtrace(level),
        }
    }

    pub fn new_spanless_with_detailed_level(id: ErrorId, message: impl Display) -> Self {
        Self::new_spanless(id, message, ErrorLevel::Detailed)
    }

    pub fn new_without_snippet(
        id: ErrorId,
        spanned: &impl Spanned,
        message: impl Display,
        level: ErrorLevel,
    ) -> Self {
        ErrorDetail {
            id,
            span: Some(spanned.span().into_owned()),
            message: message.to_string(),
            secondary_message: None,
            show_snippet: false,
            level,
            backtrace: capture_backtrace(level),
        }
    }

    pub fn new_without_snippet_with_detailed_level(
        id: ErrorId,
        spanned: &impl Spanned,
        message: impl Display,
    ) -> Self {
        Self::new_without_snippet(id, spanned, message, ErrorLevel::Detailed)
    }

    pub fn id(&self) -> ErrorId {
        self.id
    }

    pub fn span(&self) -> Option<&Span> {
        self.span.as_ref()
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn secondary_message(&self) -> Option<&str> {
        self.secondary_message.as_deref()
    }

    pub fn level(&self) -> ErrorLevel {
        self.level
    }

    pub fn backtrace(&self) -> Option<&Backtrace> {
        self.backtrace
            .as_deref()
            .filter(|b| b.status() == BacktraceStatus::Captured)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Error {
    // is never empty
    details: Vec<ErrorDetail>,
}

impl Error {
    pub fn from_details(details: Vec<ErrorDetail>) -> Self {
        assert!(
            !details.is_empty(),
            "error must contain at least one detail"
        );
        Self { details }
    }

    pub fn new(
        id: ErrorId,
        spanned: &impl Spanned,
        message: impl Display,
        secondary_message: impl Display,
        level: ErrorLevel,
    ) -> Error {
        let detail = ErrorDetail::new(
            id,
            spanned,
            message,
            Some(secondary_message.to_string()),
            level,
        );
        Self::from_details(vec![detail])
    }

    /// Create an error with a single detail at the error location.
    pub fn new_with_detailed_level(
        id: ErrorId,
        spanned: &impl Spanned,
        message: impl Display,
        secondary_message: impl Display,
    ) -> Error {
        Self::new(
            id,
            spanned,
            message,
            secondary_message,
            ErrorLevel::Detailed,
        )
    }

    pub fn new_without_snippet(
        id: ErrorId,
        spanned: &impl Spanned,
        message: impl Display,
        level: ErrorLevel,
    ) -> Error {
        let detail = ErrorDetail::new_without_snippet(id, spanned, message, level);
        Self::from_details(vec![detail])
    }

    pub fn new_without_snippet_with_detailed_level(
        id: ErrorId,
        spanned: &impl Spanned,
        message: impl Display,
    ) -> Error {
        Self::new_without_snippet(id, spanned, message, ErrorLevel::Detailed)
    }

    pub fn new_spanless(id: ErrorId, message: impl Display, level: ErrorLevel) -> Error {
        let detail = ErrorDetail::new_spanless(id, message, level);
        Self::from_details(vec![detail])
    }

    /// Create an error that is not attached to any span.
    pub fn new_spanless_with_detailed_level(id: ErrorId, message: impl Display) -> Error {
        Self::new_spanless(id, message, ErrorLevel::Detailed)
    }

    pub fn from_anyhow(
        error: anyhow::Error,
        fallback_id: ErrorId,
        fallback_span: &impl Spanned,
        fallback_level: ErrorLevel,
    ) -> Self {
        match error.downcast::<Self>() {
            Ok(v) => v,
            Err(err) => {
                let str = err.to_string();
                Error::new(fallback_id, fallback_span, str.clone(), str, fallback_level)
            }
        }
    }

    pub fn from_anyhow_with_detailed_level(
        error: anyhow::Error,
        fallback_id: ErrorId,
        fallback_span: &impl Spanned,
    ) -> Self {
        Self::from_anyhow(error, fallback_id, fallback_span, ErrorLevel::Detailed)
    }

    /// Add a detail to the error.
    ///
    /// Detail is a message attached to a code span.
    pub fn add_new_detail(&mut self, spanned: &impl Spanned, message: impl Display) {
        self.details.push(ErrorDetail::new(
            self.id(),
            spanned,
            message,
            None,
            self.level(),
        ));
    }

    pub fn add_spanless_detail(&mut self, message: impl Display) {
        self.details
            .push(ErrorDetail::new_spanless(self.id(), message, self.level()));
    }

    pub fn add_detail(&mut self, detail: ErrorDetail) {
        self.details.push(detail);
    }

    pub fn add_details(&mut self, details: &[ErrorDetail]) {
        self.details.extend_from_slice(details);
    }

    pub fn add_details_from(
        &mut self,
        other: &anyhow::Error,
        spanned: &impl Spanned,
        prefix: impl Display,
    ) {
        if let Some(other) = other.downcast_ref::<Self>() {
            self.add_new_detail(spanned, format!("{}: {}", prefix, other.details[0].message));
            self.add_details(&other.details[1..]);
        } else {
            self.add_new_detail(spanned, other.to_string());
        }
    }

    /// Add a detail to the error.
    ///
    /// Detail is a message attached to a code span.
    #[must_use]
    pub fn with_detail(mut self, span: &impl Spanned, message: impl Display) -> Self {
        self.add_new_detail(span, message);
        self
    }

    /// Add a note to the error.
    #[must_use]
    pub fn with_spanless_detail(mut self, note: impl Display) -> Self {
        self.add_spanless_detail(note);
        self
    }

    pub fn id(&self) -> ErrorId {
        self.details.first().unwrap().id
    }

    pub fn span(&self) -> Option<&Span> {
        self.details.iter().find_map(|d| d.span())
    }

    pub fn message(&self) -> &str {
        &self.details.first().unwrap().message
    }

    pub fn details(&self) -> &[ErrorDetail] {
        &self.details
    }

    pub fn level(&self) -> ErrorLevel {
        self.details.first().unwrap().level
    }

    pub fn backtrace(&self) -> Option<&Backtrace> {
        self.details.iter().find_map(|d| d.backtrace())
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(span) = self.span() {
            let id = span.file().clone();
            let content = span.file_content().clone();
            let range = span.byte_range();

            let mut sources = HashMap::new();
            sources.insert(id.clone(), content);

            let color = !SUPPRESS_COLOR.with(Cell::get);
            let mut report = ariadne::Report::build(ReportKind::Error, (id.clone(), range))
                .with_config(
                    Config::default()
                        .with_color(color)
                        .with_index_type(ariadne::IndexType::Byte),
                )
                .with_message(self.message());
            for (i, detail) in self.details.iter().enumerate() {
                if let Some(span) = detail.span() {
                    if !detail.show_snippet {
                        continue;
                    }
                    let id = span.file().clone();
                    let content = span.file_content().clone();
                    let range = span.byte_range();
                    // This can overwrite a previous entry, but that's okay because
                    // they all have the same value.
                    sources.insert(id.clone(), content);
                    // Even though an error always contains a span, `ariadne` will not
                    // display a code snippet for it unless there is a label with that span.
                    let detail_message = if i == 0 {
                        detail.secondary_message().unwrap_or(detail.message())
                    } else {
                        detail.message()
                    };
                    report =
                        report.with_label(Label::new((id, range)).with_message(detail_message));
                    // if let Some(backtrace) = detail.backtrace()
                    //     && backtrace.status() == BacktraceStatus::Captured
                    // {
                    //     report = report.with_note(backtrace);
                    // }
                } else {
                    report = report.with_note(detail.message());
                }
            }
            let report = report.finish();
            let cache = FnCache::new(|id: &Arc<str>| {
                sources
                    .get(id)
                    .context("missing source when formatting error")
            });
            let mut output_buffer = Vec::new();
            report.write(cache, &mut output_buffer).map_err(|err| {
                error!(?err, "error formatting failed");
                fmt::Error
            })?;
            let text = String::from_utf8(output_buffer).unwrap();
            for line in text.lines() {
                writeln!(f, "{}", line.trim_end())?;
            }
        } else {
            writeln!(f, "Error: {}", self.message())?;
            for (i, detail) in self.details.iter().enumerate() {
                if i != 0 {
                    writeln!(f, "* {}", detail.message())?;
                }
                // if let Some(backtrace) = detail.backtrace()
                //     && backtrace.status() == BacktraceStatus::Captured
                // {
                //     writeln!(f, "{}", backtrace)?;
                // }
            }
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

pub fn unsupported(span: &impl Spanned, what: impl Display, level: ErrorLevel) -> Error {
    Error::new(
        ErrorId::Unsupported,
        span,
        format!("unsupported {what}"),
        "unsupported",
        level,
    )
}

pub fn unsupported_with_detailed_level(span: &impl Spanned, what: impl Display) -> Error {
    unsupported(span, what, ErrorLevel::Detailed)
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
