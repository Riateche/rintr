use {
    ariadne::{Config, FnCache, Label, ReportKind},
    core::fmt,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        backtrace::{Backtrace, BacktraceStatus},
        cell::Cell,
        collections::HashMap,
        convert::Infallible,
        fmt::{Debug, Display},
        sync::Arc,
    },
    syn::spanned::Spanned,
    tracing::error,
};

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[macro_export]
macro_rules! ensure1 {
    ($condition:expr, $error:expr $(,)?) => {
        if !$condition {
            return $crate::Result::Err($error.into());
        }
    };
    ($condition:expr, $level:expr, $message:expr $(,)?) => {
        if !$condition {
            return $crate::Result::Err(
                $crate::Error::new_spanless($crate::ErrorId::Internal, $message, $level).into(),
            );
        }
    };
}

#[macro_export]
macro_rules! bail1 {
    ($error:expr $(,)?) => {
        return $crate::Result::Err($error.into())
    };
    ($level:expr, $message:expr $(,)?) => {
        return $crate::Result::Err(
            $crate::Error::new_spanless($crate::ErrorId::Internal, $message, $level).into(),
        )
    };
}

pub trait Context1<T, E> {
    /// Wrap the error value with additional context.
    fn context1<C>(self, level: ErrorLevel, context: C) -> Result<T, Error>
    where
        C: Display + Send + Sync + 'static;

    /// Wrap the error value with additional context that is evaluated lazily
    /// only once an error does occur.
    fn with_context1<C, F>(self, level: ErrorLevel, f: F) -> Result<T, Error>
    where
        C: Display + Send + Sync + 'static,
        F: FnOnce() -> C;
}

impl<T> Context1<T, Infallible> for Option<T> {
    fn context1<C>(self, level: ErrorLevel, context: C) -> Result<T, Error>
    where
        C: Display + Send + Sync + 'static,
    {
        // Not using ok_or_else to save 2 useless frames off the captured
        // backtrace.
        match self {
            Some(ok) => Ok(ok),
            None => Err(Error::new_spanless(ErrorId::Internal, context, level)),
        }
    }

    fn with_context1<C, F>(self, level: ErrorLevel, context: F) -> Result<T, Error>
    where
        C: Display + Send + Sync + 'static,
        F: FnOnce() -> C,
    {
        match self {
            Some(ok) => Ok(ok),
            None => Err(Error::new_spanless(ErrorId::Internal, context(), level)),
        }
    }
}

/// Wrap `err` so that `context` becomes the main message.
///
/// When the original is already one of our [`Error`]s, its details are carried over intact so
/// spans and ids survive. Any other error only has [`Display`], so it becomes a spanless detail.
fn error_with_context<E>(err: E, context: impl Display, level: ErrorLevel) -> Error
where
    E: std::error::Error + 'static,
{
    let mut wrapped = Error::new_spanless(ErrorId::Internal, context, level);
    // No specialization on stable, so distinguish our own error at runtime. This costs a
    // downcast on the error path only.
    if let Some(original) = (&err as &dyn std::any::Any).downcast_ref::<Error>() {
        wrapped.add_details(original.details());
    } else {
        wrapped.add_spanless_detail(err);
    }
    wrapped
}

/// The context message becomes the error's main message; the original error is kept as
/// detail(s) below it.
///
/// Note that `anyhow::Error` deliberately does not implement [`std::error::Error`], so a
/// `Result<_, anyhow::Error>` needs `.map_err(Error::from_anyhow_shim)` before `context1`.
/// That is intentional: it keeps the remaining anyhow boundaries greppable.
impl<T, E> Context1<T, E> for Result<T, E>
where
    E: std::error::Error + 'static,
{
    fn context1<C>(self, level: ErrorLevel, context: C) -> Result<T, Error>
    where
        C: Display + Send + Sync + 'static,
    {
        match self {
            Ok(ok) => Ok(ok),
            Err(err) => Err(error_with_context(err, context, level)),
        }
    }

    fn with_context1<C, F>(self, level: ErrorLevel, context: F) -> Result<T, Error>
    where
        C: Display + Send + Sync + 'static,
        F: FnOnce() -> C,
    {
        match self {
            Ok(ok) => Ok(ok),
            Err(err) => Err(error_with_context(err, context(), level)),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ThreadLocalConfig {
    pub suppress_color: bool,
    pub suppress_backtrace: bool,
}

thread_local! {
    static THREAD_LOCAL_CONFIG: Cell<ThreadLocalConfig> = const {
        Cell::new(ThreadLocalConfig { suppress_color: false, suppress_backtrace: false })
    };
}

/// Run `f` with colored error output suppressed on this thread.
///
/// Nested calls restore the previous setting on exit, so this composes safely.
pub fn with_thread_local_config<R>(config: ThreadLocalConfig, f: impl FnOnce() -> R) -> R {
    let prev = THREAD_LOCAL_CONFIG.with(|s| s.replace(config));
    let _guard = scopeguard::guard((), |_| THREAD_LOCAL_CONFIG.with(|s| s.set(prev)));
    f()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ErrorLevel {
    /// If an error occurs, it won't be shown to the user.
    /// Any message and diagnostic generation can be skipped.
    Minimal,
    /// Error should be generated normally and backtraces should be captured (if enabled globally).
    Detailed,
}

impl ErrorLevel {
    pub fn backtrace_enabled(&self) -> bool {
        match self {
            ErrorLevel::Minimal => false,
            ErrorLevel::Detailed => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ErrorId {
    Internal,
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

    pub fn new_without_snippet(
        id: ErrorId,
        spanned: &impl Spanned,
        message: impl Display,
        level: ErrorLevel,
    ) -> Error {
        let detail = ErrorDetail::new_without_snippet(id, spanned, message, level);
        Self::from_details(vec![detail])
    }

    pub fn new_spanless(id: ErrorId, message: impl Display, level: ErrorLevel) -> Error {
        let detail = ErrorDetail::new_spanless(id, message, level);
        Self::from_details(vec![detail])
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

    /// Bridge for code that still calls into `anyhow`-returning functions.
    ///
    /// A plain `anyhow` error has no span, so it becomes a *spanless* error. Using
    /// `Span::call_site()` as a fallback would make it render as an empty code snippet at
    /// `:1:1` instead of as plain text.
    pub fn from_anyhow_shim(error: anyhow::Error) -> Self {
        match error.downcast::<Self>() {
            Ok(error) => error,
            Err(error) => {
                Error::new_spanless(ErrorId::Internal, error.to_string(), ErrorLevel::Detailed)
            }
        }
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
        let (suppress_color, suppress_backtrace) = THREAD_LOCAL_CONFIG.with(|c| {
            let config = c.get();
            (config.suppress_color, config.suppress_backtrace)
        });
        if let Some(span) = self.span() {
            let id = span.file().clone();
            let content = span.file_content().clone();
            let range = span.byte_range();

            let mut sources = HashMap::new();
            sources.insert(id.clone(), content);

            let mut report = ariadne::Report::build(ReportKind::Error, (id.clone(), range))
                .with_config(
                    Config::default()
                        .with_color(!suppress_color)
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
                    if !suppress_backtrace
                        && let Some(backtrace) = detail.backtrace()
                        && backtrace.status() == BacktraceStatus::Captured
                    {
                        report = report.with_note(backtrace);
                    }
                } else {
                    report = report.with_note(detail.message());
                }
            }
            let report = report.finish();
            let cache = FnCache::new(|id: &Arc<str>| {
                sources
                    .get(id)
                    .context1(ErrorLevel::Detailed, "missing source when formatting error")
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
                if !suppress_backtrace
                    && let Some(backtrace) = detail.backtrace()
                    && backtrace.status() == BacktraceStatus::Captured
                {
                    writeln!(f, "{}", backtrace)?;
                }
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

#[derive(Debug, Default, thiserror::Error)]
pub struct Errors(pub Vec<Error>);

impl From<Error> for Errors {
    fn from(error: Error) -> Self {
        Self(vec![error])
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn suppressed<R>(f: impl FnOnce() -> R) -> R {
        with_thread_local_config(
            ThreadLocalConfig {
                suppress_color: true,
                suppress_backtrace: true,
            },
            f,
        )
    }

    #[test]
    fn context1_on_option() {
        let err = None::<()>
            .context1(ErrorLevel::Detailed, "no value")
            .unwrap_err();
        assert_eq!(err.id(), ErrorId::Internal);
        assert_eq!(err.message(), "no value");
        assert_eq!(err.details().len(), 1);
    }

    #[test]
    fn context1_on_result_with_foreign_error() {
        let inner: std::result::Result<(), _> = "x".parse::<i32>().map(|_| ());
        let err = inner
            .context1(ErrorLevel::Detailed, "while parsing config")
            .unwrap_err();
        assert_eq!(err.id(), ErrorId::Internal);
        assert_eq!(err.message(), "while parsing config");
        assert_eq!(err.details().len(), 2);
        insta::assert_snapshot!(suppressed(|| err.to_string()), @r"
        Error: while parsing config
        * invalid digit found in string
        ");
    }

    #[test]
    fn context1_on_result_with_our_own_error_keeps_details() {
        let err = suppressed(|| {
            let inner: Result<()> = Err(Error::new_spanless(
                ErrorId::UnresolvedName,
                "cannot find `foo`",
                ErrorLevel::Minimal,
            )
            .with_spanless_detail("did you mean `food`?"));
            inner
                .context1(ErrorLevel::Minimal, "while resolving import")
                .unwrap_err()
        });
        assert_eq!(err.id(), ErrorId::Internal);
        assert_eq!(err.message(), "while resolving import");
        // Context detail + both details of the original, not one flattened string.
        assert_eq!(err.details().len(), 3);
        assert_eq!(err.details()[1].id(), ErrorId::UnresolvedName);
        assert_eq!(err.details()[1].message(), "cannot find `foo`");
        assert_eq!(err.details()[2].message(), "did you mean `food`?");
    }

    #[test]
    fn context1_preserves_span_of_our_own_error() {
        let inner: Result<()> = Err(Error::new(
            ErrorId::UnresolvedName,
            &Span::call_site(),
            "cannot find `foo`",
            "not found",
            ErrorLevel::Minimal,
        ));
        let original_span = inner.as_ref().unwrap_err().span().cloned();
        assert!(original_span.is_some());
        let err = inner
            .context1(ErrorLevel::Minimal, "while resolving import")
            .unwrap_err();
        // The span survives the wrap, so the report can still render a code snippet.
        assert_eq!(
            err.span().map(|s| s.byte_range()),
            original_span.map(|s| s.byte_range())
        );
    }
}
