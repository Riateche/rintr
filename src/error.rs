use {
    ariadne::{Config, Label, ReportKind, Source},
    core::fmt,
    parking_lot::RwLock,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
        backtrace::{Backtrace, BacktraceStatus},
        cell::Cell,
        collections::HashMap,
        convert::Infallible,
        fmt::{Debug, Display},
        sync::{Arc, LazyLock},
    },
    syn::spanned::Spanned,
    tracing::error,
};

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[macro_export]
macro_rules! ensure {
    ($condition:expr, $error:expr $(,)?) => {
        if !$condition {
            return $crate::Result::Err($error.into());
        }
    };
    // A string literal is treated as a format string, so `ensure!(c, level, "{x} is
    // wrong")` interpolates like `format!` does.
    ($condition:expr, $level:expr, $format:literal $(, $($arg:tt)*)?) => {
        if !$condition {
            return $crate::Result::Err(
                $crate::Error::new_spanless(
                    $crate::ErrorId::Internal,
                    ::std::format_args!($format $(, $($arg)*)?),
                    $level,
                )
                .into(),
            );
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
macro_rules! bail {
    ($error:expr $(,)?) => {
        return $crate::Result::Err($error.into())
    };
    // A string literal is treated as a format string, so `bail!(level, "{x} is wrong")`
    // interpolates like `format!` does.
    ($level:expr, $format:literal $(, $($arg:tt)*)?) => {
        return $crate::Result::Err(
            $crate::Error::new_spanless(
                $crate::ErrorId::Internal,
                ::std::format_args!($format $(, $($arg)*)?),
                $level,
            )
            .into(),
        )
    };
    ($level:expr, $message:expr $(,)?) => {
        return $crate::Result::Err(
            $crate::Error::new_spanless($crate::ErrorId::Internal, $message, $level).into(),
        )
    };
}

pub trait Context<T, E> {
    /// Wrap the error value with additional context.
    fn context<C>(self, level: ErrorLevel, context: C) -> Result<T, Error>
    where
        C: Display + Send + Sync + 'static;

    /// Wrap the error value with additional context that is evaluated lazily
    /// only once an error does occur.
    fn with_context<C, F>(self, level: ErrorLevel, f: F) -> Result<T, Error>
    where
        C: Display + Send + Sync + 'static,
        F: FnOnce() -> C;
}

impl<T> Context<T, Infallible> for Option<T> {
    fn context<C>(self, level: ErrorLevel, context: C) -> Result<T, Error>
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

    fn with_context<C, F>(self, level: ErrorLevel, context: F) -> Result<T, Error>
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
impl<T, E> Context<T, E> for Result<T, E>
where
    E: std::error::Error + 'static,
{
    fn context<C>(self, level: ErrorLevel, context: C) -> Result<T, Error>
    where
        C: Display + Send + Sync + 'static,
    {
        match self {
            Ok(ok) => Ok(ok),
            Err(err) => Err(error_with_context(err, context, level)),
        }
    }

    fn with_context<C, F>(self, level: ErrorLevel, context: F) -> Result<T, Error>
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

pub trait WithErrSpan: Sized {
    /// See [`Error::with_span`].
    fn with_err_span(self, spanned: &impl Spanned) -> Self;

    /// See [`Error::or_span`].
    fn or_err_span(self, spanned: &impl Spanned) -> Self;
}

impl<T> WithErrSpan for Result<T, Error> {
    fn with_err_span(self, spanned: &impl Spanned) -> Self {
        self.map_err(|err| err.with_span(spanned))
    }

    fn or_err_span(self, spanned: &impl Spanned) -> Self {
        self.map_err(|err| err.or_span(spanned))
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
    UnresolvedMethod,
    AssociatedItemNotFound,
    InvalidNumberOfArguments,
    TypeMismatch,
    Unsupported,
    UndefinedBehavior,
    Tokenizer,
    KeywordNotAtStartOfPath,
    KeywordInGlobalPath,
    EmptyPath,
    TooManySuperInPath,
    UnresolvedNameInPath,
    DescendIntoEnumVariant,
    DuplicateName,
    ExpectedExpression,
    ExpectedFunction,
    ExpectedTrait,
    ExpectedType,
    InvalidLiteral,
    MissingOperatorTraitImplementation,
    /// E0261
    UndeclaredLifetime,
    /// E0106
    MissingLifetimeSpecifier,
    /// E0726
    ImplicitElidedLifetime,
    /// A lifetime parameter declared after a type or const parameter.
    MisplacedLifetimeParameter,
    /// E0382
    BorrowOfMovedValue,
    /// E0499
    MutableBorrowTwice,
    /// E0502
    ConflictingBorrow,
    /// E0503
    UseWhileBorrowed,
    /// E0505
    MoveWhileBorrowed,
    /// E0506
    AssignWhileBorrowed,
    /// E0515
    ReturnsLocalReference,
    /// E0521
    BorrowedDataEscapes,
    /// E0597
    DoesNotLiveLongEnough,
    /// No code: `rustc` reports it as a plain error.
    LifetimeMayNotLiveLongEnough,
    /// E0713
    BorrowInUseWhenDestructorRuns,
    /// E0716
    TemporaryDroppedWhileBorrowed,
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
    InvalidBoundModifier,
    BreakOutsideLoop,
    ContinueOutsideLoop,
    NonExhaustivePatterns,
    BreakWithoutLabelInCondition,
    ContinueWithoutLabelInCondition,
    BreakWithoutLabelInLabeledBlock,
    ContinueWithoutLabelInLabeledBlock,
    ContinuePointingToLabeledBlock,
    MisplacedLet,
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
    MethodTraitBoundNotSatisfied,
    MultipleErrors,
    MissingGenerics,
    Unknown,
    UnsizedType,
    DiscriminantConflict,
    UninitializedMemoryRead,
    ConstStdoutAccess,
    CyclicDefinition,
    UninitializedPlace,
    MoveOutOfTypeImplementingDrop,
    Panicked,
    IndexOutOfBounds,
    StackOverflow,
    InvalidConstParameterValue,
    ExpectedTypeParameter,
    MissingQSelf,
    AmbiguousAssociatedItem,
    GenericParamFromOuterItem,
    EmptyUnion,
    InvalidUnionFields,
    InvalidFormatString,
    InvalidRepr,
    GenericParamInConstOperation,
    NotDynCompatible,
    UnsafeOperation,
    UnsafeImplMismatch,
    /// E0407, E0437, E0438
    NotMemberOfTrait,
    /// E0323, E0324, E0325
    TraitItemKindMismatch,
    /// E0046
    MissingTraitItems,
    /// E0185, E0186
    TraitMethodReceiverMismatch,
    /// E0049, E0053 for the kind of a parameter, E0643
    TraitItemGenericsMismatch,
    /// E0195
    TraitItemLifetimesMismatch,
    /// E0050
    TraitMethodArgumentCountMismatch,
    /// E0053, E0326
    TraitItemTypeMismatch,
    /// E0276
    StricterImplRequirements,
    NotMutable,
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

pub static MINIMAL_ERROR: LazyLock<Error> = LazyLock::new(|| {
    Error::new_spanless(
        ErrorId::Unknown,
        "error (details omitted due to error level)",
        ErrorLevel::Minimal,
    )
});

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

    /// A spanless error with a secondary message.
    ///
    /// The secondary message is not displayed for spanless errors. However, if a span
    /// is attached to the error later, the secondary message will be displayed.
    pub fn new_spanless_with_secondary(
        id: ErrorId,
        message: impl Display,
        secondary_message: impl Display,
        level: ErrorLevel,
    ) -> Error {
        Self::new_spanless(id, message, level)
            .with_secondary_message(Some(secondary_message.to_string()))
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

    /// Add a detail to the error.
    ///
    /// Detail is a message attached to a code span.
    #[must_use]
    pub fn with_detail(mut self, span: &impl Spanned, message: impl Display) -> Self {
        self.add_new_detail(span, message);
        self
    }

    #[must_use]
    pub fn with_details(mut self, details: &[ErrorDetail]) -> Self {
        self.add_details(details);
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

    pub fn details_filtering_first(&self, skip_first_if_id: ErrorId) -> &[ErrorDetail] {
        if self.details[0].id == skip_first_if_id {
            &self.details[1..]
        } else {
            &self.details
        }
    }

    pub fn level(&self) -> ErrorLevel {
        self.details.first().unwrap().level
    }

    pub fn backtrace(&self) -> Option<&Backtrace> {
        self.details.iter().find_map(|d| d.backtrace())
    }

    pub fn set_first_message(&mut self, message: impl Display, secondary_message: Option<String>) {
        self.details[0].message = message.to_string();
        self.details[0].secondary_message = secondary_message;
    }

    pub fn with_first_message(
        mut self,
        message: impl Display,
        secondary_message: Option<String>,
    ) -> Self {
        self.set_first_message(message, secondary_message);
        self
    }

    pub fn set_secondary_message(&mut self, secondary_message: Option<String>) {
        self.details[0].secondary_message = secondary_message;
    }

    pub fn with_secondary_message(mut self, secondary_message: Option<String>) -> Self {
        self.set_secondary_message(secondary_message);
        self
    }

    /// Attach a span, adding an "at this location" detail if there already is one.
    ///
    /// Use this when the extra label is the point. To fill in a span that a deeper call
    /// could not know, without burying the location it did report, use [`Error::or_span`].
    #[must_use]
    pub fn with_span(mut self, spanned: &impl Spanned) -> Self {
        if self.details[0].span.is_none() {
            self.set_main_span(spanned);
        } else {
            self.add_new_detail(spanned, "at this location");
        }
        self
    }

    /// Fill in the span of every detail that deferred naming a location.
    ///
    /// Unlike [`Error::with_span`], this never adds a detail. It is the retrofit tool for
    /// errors built spanless deep in a call chain and handed the caller's span at the
    /// boundary: a detail that already reported a location keeps it, so a precise span is
    /// never buried under the coarser one of an outer frame.
    ///
    /// Besides the main detail, this fills any detail that carries a label but no span --
    /// a label with nothing to label is one that a callee built expecting its caller to
    /// supply the location, and which was then harvested into this error. Plain notes
    /// (see [`Error::with_spanless_detail`]) carry no label and stay notes.
    #[must_use]
    pub fn or_span(mut self, spanned: &impl Spanned) -> Self {
        let span = spanned.span().into_owned();
        if !is_renderable(&span) {
            return self;
        }
        for (i, detail) in self.details.iter_mut().enumerate() {
            if detail.span.is_some() || !(i == 0 || detail.secondary_message.is_some()) {
                continue;
            }
            detail.span = Some(span.clone());
            detail.show_snippet = true;
        }
        self
    }

    fn set_main_span(&mut self, spanned: &impl Spanned) {
        let span = spanned.span().into_owned();
        // A span with no source behind it would render as an empty `ariadne` snippet,
        // which reads worse than having no snippet at all.
        if is_renderable(&span) {
            self.details[0].span = Some(span);
            self.details[0].show_snippet = true;
        }
    }
}

/// Whether a span points into real source code.
///
/// `Span::call_site()` -- which is also what a node that produced no tokens degrades to --
/// carries an empty source, so there is nothing to show for it.
fn is_renderable(span: &Span) -> bool {
    !span.file_content().is_empty()
}

/// Files at least this long have their [`Source`] built once and kept, by [`shared_source`].
///
/// Building a `Source` indexes every line of the file. That is nothing for a test program,
/// but `core` and `alloc` run to hundreds of thousands of lines, and every error that points
/// into them would otherwise pay for indexing the whole file again.
const SHARED_SOURCE_MIN_LEN: usize = 64 * 1024;

type SharedSource = Arc<Source<Arc<str>>>;

/// The [`Source`] of a large file, built the first time an error points into it.
///
/// Keyed by the address of the file's text. The entry holds that text alive, so no other
/// file can come to occupy the address while the entry exists. Entries are never evicted:
/// only large files are kept, and there are few of those -- `core`, `alloc`, and whatever
/// large crates the program loads.
fn shared_source(content: &Arc<str>) -> SharedSource {
    static SOURCES: LazyLock<RwLock<HashMap<usize, SharedSource>>> =
        LazyLock::new(Default::default);
    let key = content.as_ptr().addr();
    if let Some(source) = SOURCES.read().get(&key) {
        return source.clone();
    }
    // Built outside the lock: indexing a large file is the slow part, and a concurrent
    // first error in the same file just builds an identical copy that loses the race.
    let source = Arc::new(Source::from(content.clone()));
    SOURCES.write().entry(key).or_insert(source).clone()
}

/// The sources one report draws its snippets from, by file name.
#[derive(Default)]
struct ReportSources(HashMap<Arc<str>, SharedSource>);

impl ReportSources {
    fn add(&mut self, span: &Span) {
        let content = span.file_content();
        // Every span from the same file shares one text, so the first one is enough.
        self.0.entry(span.file().clone()).or_insert_with(|| {
            if content.len() >= SHARED_SOURCE_MIN_LEN {
                shared_source(content)
            } else {
                Arc::new(Source::from(content.clone()))
            }
        });
    }
}

impl ariadne::Cache<Arc<str>> for ReportSources {
    type Storage = Arc<str>;

    fn fetch(&mut self, id: &Arc<str>) -> Result<&Source<Arc<str>>, impl Debug> {
        self.0
            .get(id)
            .map(|source| &**source)
            .context(ErrorLevel::Detailed, "missing source when formatting error")
    }

    fn display<'a>(&self, id: &'a Arc<str>) -> Option<impl Display + 'a> {
        Some(id)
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
            let range = span.byte_range();

            let mut sources = ReportSources::default();
            sources.add(span);

            let mut report = ariadne::Report::build(ReportKind::Error, (id.clone(), range))
                .with_config(
                    Config::default()
                        .with_color(!suppress_color)
                        .with_index_type(ariadne::IndexType::Byte),
                )
                .with_message(self.message());
            for (i, detail) in self.details.iter().enumerate() {
                // Even though an error always contains a span, `ariadne` will not
                // display a code snippet for it unless there is a label with that span.
                let detail_message = if i == 0 {
                    detail.secondary_message().unwrap_or(detail.message())
                } else {
                    detail.message()
                };

                if let Some(span) = detail.span() {
                    if !detail.show_snippet {
                        continue;
                    }
                    let id = span.file().clone();
                    let range = span.byte_range();
                    sources.add(span);

                    report = report.with_label(
                        Label::new((id, range))
                            .with_message(detail_message)
                            .with_order(i.try_into().unwrap_or(0)),
                    );
                } else if i != 0 {
                    // `details[0]` is already the report message.
                    report = report.with_note(detail.message());
                }
                if !suppress_backtrace
                    && let Some(backtrace) = detail.backtrace()
                    && backtrace.status() == BacktraceStatus::Captured
                {
                    report =
                        report.with_note(format!("Backtrace for {detail_message:?}:\n{backtrace}"));
                }
            }
            let report = report.finish();
            let mut output_buffer = Vec::new();
            report.write(sources, &mut output_buffer).map_err(|err| {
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
                    writeln!(f, "Backtrace:\n{}", backtrace)?;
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

/// The program did something Rust calls undefined behaviour, and we caught it.
///
/// [`override_fn`](crate::builtins) adds the call span on the way out, via [`Error::or_span`].
pub fn undefined_behavior_spanless(what: impl Display, level: ErrorLevel) -> Error {
    Error::new_spanless_with_secondary(
        ErrorId::UndefinedBehavior,
        format!("undefined behavior: {what}"),
        "undefined behavior",
        level,
    )
}

/// Convert a `syn` parse failure into one of our errors, keeping its span.
///
/// `syn::Error` only has [`Display`], so every call site used to spell this out by hand.
pub fn syntax_error(err: &syn::Error, level: ErrorLevel) -> Error {
    Error::new(
        ErrorId::SyntaxError,
        &err.span(),
        err,
        "invalid syntax",
        level,
    )
}

/// [`unsupported`] for a callee that cannot name a location.
///
/// The span is expected to arrive from an outer frame via [`Error::or_span`].
pub fn unsupported_spanless(what: impl Display, level: ErrorLevel) -> Error {
    Error::new_spanless_with_secondary(
        ErrorId::Unsupported,
        format!("unsupported {what}"),
        "unsupported",
        level,
    )
}

pub struct ResultCollector {
    span: Span,
    level: ErrorLevel,
    details: Vec<ErrorDetail>,
    num_errors: usize,
}

impl ResultCollector {
    pub fn new(level: ErrorLevel, spanned: &impl Spanned) -> Self {
        Self {
            num_errors: 0,
            level,
            span: spanned.span().into_owned(),
            details: Vec::new(),
        }
    }

    /// Whether anything collected so far failed.
    pub fn has_errors(&self) -> bool {
        self.num_errors > 0
    }

    pub fn add(&mut self, result: Result<()>) {
        if let Err(err) = result {
            self.add_error(err);
        }
    }

    /// Collect the error, if any, and hand back the value on success.
    ///
    /// `None` means the caller should skip the work that depends on the value while
    /// still going through with everything else it can report.
    #[must_use]
    pub fn add_value<T>(&mut self, result: Result<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(err) => {
                self.add_error(err);
                None
            }
        }
    }

    fn add_error(&mut self, err: Error) {
        self.num_errors += 1;
        if self.level == ErrorLevel::Detailed {
            self.details
                .extend_from_slice(err.details_filtering_first(ErrorId::MultipleErrors));
        }
    }
}

impl From<ResultCollector> for Result<()> {
    fn from(value: ResultCollector) -> Self {
        if value.num_errors == 0 {
            Ok(())
        } else if value.level != ErrorLevel::Detailed {
            // No details were collected, so there is nothing to report beyond the failure.
            Err(MINIMAL_ERROR.clone())
        } else if value.num_errors == 1 {
            Err(Error::from_details(value.details))
        } else {
            Err(Error::new(
                ErrorId::MultipleErrors,
                &value.span,
                format!("{} errors encountered", value.num_errors),
                "multiple errors",
                value.level,
            )
            .with_details(&value.details))
        }
    }
}

pub trait VecErrorDetailExt {
    fn add_details_filtering_first(
        &mut self,
        error_level: ErrorLevel,
        err: &Error,
        skip_first_if_id: ErrorId,
    );
}

impl VecErrorDetailExt for Vec<ErrorDetail> {
    fn add_details_filtering_first(
        &mut self,
        error_level: ErrorLevel,
        err: &Error,
        skip_first_if_id: ErrorId,
    ) {
        if error_level == ErrorLevel::Detailed {
            for detail in err.details_filtering_first(skip_first_if_id) {
                if !self.iter().any(|d| {
                    d.span().map(|span| span.byte_range())
                        == detail.span().map(|span| span.byte_range())
                        && d.message == detail.message
                }) {
                    self.push(detail.clone());
                }
            }
        }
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
    fn context_on_option() {
        let err = None::<()>
            .context(ErrorLevel::Detailed, "no value")
            .unwrap_err();
        assert_eq!(err.id(), ErrorId::Internal);
        assert_eq!(err.message(), "no value");
        assert_eq!(err.details().len(), 1);
    }

    #[test]
    fn context_on_result_with_foreign_error() {
        let inner: std::result::Result<(), _> = "x".parse::<i32>().map(|_| ());
        let err = inner
            .context(ErrorLevel::Detailed, "while parsing config")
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
    fn context_on_result_with_our_own_error_keeps_details() {
        let err = suppressed(|| {
            let inner: Result<()> = Err(Error::new_spanless(
                ErrorId::UnresolvedName,
                "cannot find `foo`",
                ErrorLevel::Minimal,
            )
            .with_spanless_detail("did you mean `food`?"));
            inner
                .context(ErrorLevel::Minimal, "while resolving import")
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
    fn context_preserves_span_of_our_own_error() {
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
            .context(ErrorLevel::Minimal, "while resolving import")
            .unwrap_err();
        // The span survives the wrap, so the report can still render a code snippet.
        assert_eq!(
            err.span().map(|s| s.byte_range()),
            original_span.map(|s| s.byte_range())
        );
    }

    /// A span pointing into real source, as opposed to `Span::call_site()`.
    fn real_span() -> Span {
        crate::parser::parse_tokens("test.rs", "fn a() {}")
            .unwrap()
            .into_iter()
            .next()
            .unwrap()
            .span()
            .clone()
    }

    #[test]
    fn or_span_fills_a_missing_span() {
        let span = real_span();
        let err =
            Error::new_spanless(ErrorId::Internal, "boom", ErrorLevel::Detailed).or_span(&span);
        assert_eq!(err.span().map(|s| s.byte_range()), Some(span.byte_range()));
        assert_eq!(err.details().len(), 1);
    }

    #[test]
    fn or_span_keeps_an_existing_span_where_with_span_would_add_a_detail() {
        let inner = real_span();
        let outer = real_span();
        let spanned = || {
            Error::new(
                ErrorId::UnresolvedName,
                &inner,
                "cannot find `foo`",
                "not found",
                ErrorLevel::Detailed,
            )
        };

        // `or_span` leaves the reported location alone...
        let kept = spanned().or_span(&outer);
        assert_eq!(kept.details().len(), 1);
        assert_eq!(
            kept.span().map(|s| s.byte_range()),
            Some(inner.byte_range())
        );

        // ...where `with_span` labels the outer location too.
        let labelled = spanned().with_span(&outer);
        assert_eq!(labelled.details().len(), 2);
        assert_eq!(labelled.details()[1].message(), "at this location");
    }

    #[test]
    fn with_span_ignores_a_span_with_no_source() {
        // Same guard as `or_span`: attaching a source-less span would replace the plain
        // message with an empty snippet.
        let err = Error::new_spanless(ErrorId::Internal, "boom", ErrorLevel::Detailed)
            .with_span(&Span::call_site());
        assert!(err.span().is_none());
        assert_eq!(err.details().len(), 1);
    }

    #[test]
    fn or_span_ignores_a_span_with_no_source() {
        // An empty snippet reads worse than none, so a source-less span is not attached.
        let err = Error::new_spanless(ErrorId::Internal, "boom", ErrorLevel::Detailed)
            .or_span(&Span::call_site());
        assert!(err.span().is_none());
        assert_eq!(err.details().len(), 1);
        insta::assert_snapshot!(suppressed(|| err.to_string()), @"Error: boom");
    }

    fn message(result: Result<()>) -> String {
        result.unwrap_err().message().to_owned()
    }

    fn bail_plain_literal() -> Result<()> {
        bail!(ErrorLevel::Detailed, "plain");
    }

    fn bail_positional(x: u32) -> Result<()> {
        bail!(ErrorLevel::Detailed, "got {}", x);
    }

    fn bail_inline_capture(x: u32) -> Result<()> {
        bail!(ErrorLevel::Detailed, "got {x}");
    }

    fn bail_named(x: u32) -> Result<()> {
        bail!(ErrorLevel::Detailed, "got {value:?}", value = x);
    }

    fn bail_trailing_comma(x: u32) -> Result<()> {
        bail!(ErrorLevel::Detailed, "got {}", x,);
    }

    fn bail_expr_message(message: String) -> Result<()> {
        bail!(ErrorLevel::Detailed, message);
    }

    fn bail_error_value() -> Result<()> {
        bail!(Error::new_spanless(
            ErrorId::Internal,
            "from error value",
            ErrorLevel::Detailed
        ));
    }

    fn ensure_positional(x: u32) -> Result<()> {
        ensure!(x > 10, ErrorLevel::Detailed, "{} is too small", x);
        Ok(())
    }

    fn ensure_inline_capture(x: u32) -> Result<()> {
        ensure!(x > 10, ErrorLevel::Detailed, "{x} is too small");
        Ok(())
    }

    fn ensure_expr_message(x: u32, message: String) -> Result<()> {
        ensure!(x > 10, ErrorLevel::Detailed, message);
        Ok(())
    }

    #[test]
    fn format_arguments() {
        assert_eq!(message(bail_plain_literal()), "plain");
        assert_eq!(message(bail_positional(7)), "got 7");
        assert_eq!(message(bail_inline_capture(7)), "got 7");
        assert_eq!(message(bail_named(7)), "got 7");
        assert_eq!(message(bail_trailing_comma(7)), "got 7");
        assert_eq!(message(bail_expr_message("built".into())), "built");
        assert_eq!(message(bail_error_value()), "from error value");

        assert_eq!(message(ensure_positional(7)), "7 is too small");
        assert_eq!(message(ensure_inline_capture(7)), "7 is too small");
        assert_eq!(message(ensure_expr_message(7, "built".into())), "built");
        assert!(ensure_positional(11).is_ok());
    }
}
