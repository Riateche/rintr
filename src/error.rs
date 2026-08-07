use {
    anyhow::Context as _,
    ariadne::{Config, FnCache, Label, ReportKind},
    core::fmt,
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    std::{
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
    // TODO: level, backtrace
}

impl ErrorDetail {
    pub fn new(
        id: ErrorId,
        spanned: &impl Spanned,
        message: impl Display,
        secondary_message: Option<String>,
    ) -> Self {
        ErrorDetail {
            id,
            span: Some(spanned.span().into_owned()),
            message: message.to_string(),
            secondary_message,
        }
    }

    pub fn new_spanless(id: ErrorId, message: impl Display) -> Self {
        ErrorDetail {
            id,
            span: None,
            message: message.to_string(),
            secondary_message: None,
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

    pub fn secondary_message(&self) -> Option<&String> {
        self.secondary_message.as_ref()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Error {
    id: ErrorId,
    message: String,
    span: Span,
    details: Vec<ErrorDetail>,
    notes: Vec<String>,
}

impl Error {
    /// Create an error with a single detail at the error location.
    pub fn new(
        id: ErrorId,
        span: &impl Spanned,
        message: impl Display,
        detail_message: impl Display,
    ) -> Error {
        Self::new_empty(id, span, message.to_string()).with_detail(span, detail_message.to_string())
    }

    /// Create an error without a default detail.
    ///
    /// This allows the caller to add multiple details in arbitrary order.
    pub fn new_empty(id: ErrorId, span: &impl Spanned, message: String) -> Self {
        let span = span.span().into_owned();
        Self {
            id,
            message,
            span,
            details: Vec::new(),
            notes: Vec::new(),
        }
    }

    pub fn from_anyhow(
        error: anyhow::Error,
        fallback_id: ErrorId,
        fallback_span: &impl Spanned,
    ) -> Self {
        match error.downcast::<Self>() {
            Ok(v) => v,
            Err(err) => {
                let str = err.to_string();
                Error::new(fallback_id, fallback_span, str.clone(), str)
            }
        }
    }

    /// Add a detail to the error.
    ///
    /// Detail is a message attached to a code span.
    pub fn add_new_detail(&mut self, spanned: &impl Spanned, message: impl Display) {
        self.details
            .push(ErrorDetail::new(self.id, spanned, message, None));
    }

    pub fn add_details(&mut self, details: &[ErrorDetail]) {
        self.details.extend_from_slice(details);
    }

    pub fn add_details_from(
        &mut self,
        other: &anyhow::Error,
        span: &impl Spanned,
        prefix: impl Display,
    ) {
        if let Some(other) = other.downcast_ref::<Self>() {
            self.add_new_detail(span, format!("{}: {}", prefix, &other.message));
            for detail in &other.details {
                if detail.span() != Some(&other.span) {
                    self.details.push(detail.clone());
                }
            }
        } else {
            self.add_new_detail(span, other.to_string());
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
    pub fn with_note(mut self, note: impl Display) -> Self {
        self.notes.push(note.to_string());
        self
    }

    pub fn id(&self) -> ErrorId {
        self.id
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn details(&self) -> &[ErrorDetail] {
        &self.details
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut msg = Vec::new();

        let id = self.span.file().clone();
        let content = self.span.file_content().clone();
        let range = self.span.byte_range();

        let mut sources = HashMap::new();
        sources.insert(id.clone(), content);

        // Even though an error always contains a span, `ariadne` will not
        // display a code snippet for it unless there is a label with that span.
        let auto_detail = if self.details.is_empty() {
            Some(ErrorDetail {
                id: self.id,
                span: Some(self.span.clone()),
                message: self.message.clone(),
                secondary_message: None,
            })
        } else {
            None
        };
        let details = auto_detail.as_ref().into_iter().chain(&self.details);

        let color = !SUPPRESS_COLOR.with(Cell::get);
        let mut report = ariadne::Report::build(ReportKind::Error, (id.clone(), range))
            .with_config(
                Config::default()
                    .with_color(color)
                    .with_index_type(ariadne::IndexType::Byte),
            )
            .with_message(&self.message)
            .with_labels(details.filter_map(|detail| {
                let span = detail.span()?;
                let id = span.file().clone();
                let content = span.file_content().clone();
                let range = span.byte_range();

                // This can overwrite a previous entry, but that's okay because
                // they all have the same value.
                sources.insert(id.clone(), content);
                Some(Label::new((id, range)).with_message(&detail.message))
            }));
        for note in &self.notes {
            report.add_note(note);
        }
        let report = report.finish();
        let cache = FnCache::new(|id: &Arc<str>| {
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

pub fn unsupported(span: &impl Spanned, what: impl Display) -> Error {
    Error::new(
        ErrorId::Unsupported,
        span,
        format!("unsupported {what}"),
        "unsupported",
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
