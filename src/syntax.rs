use {
    crate::{source::Source, span::SpanExt},
    proc_macro2::LineColumn,
    std::{
        fmt::{Debug, Display, Formatter},
        hash::{Hash, Hasher},
        ops::{Deref, Range},
        sync::Arc,
    },
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Span2 {
    source: Option<Source>,
    byte_range: Range<usize>,
    start: LineColumn,
    end: LineColumn,
}

impl From<proc_macro2::Span> for Span2 {
    fn from(value: proc_macro2::Span) -> Self {
        Self {
            source: value.source(),
            byte_range: value.byte_range(),
            start: value.start(),
            end: value.end(),
        }
    }
}

/// Identifier string without span information.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IdentString(Arc<str>);

impl IdentString {
    pub fn new(ident: &str) -> Self {
        Self(ident.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&syn::Ident> for IdentString {
    fn from(value: &syn::Ident) -> Self {
        IdentString(value.to_string().into())
    }
}

impl Display for IdentString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", &self.0)
    }
}

impl Deref for IdentString {
    type Target = Arc<str>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Identifier with span information.
#[derive(Debug, Clone)]
pub struct Ident2(Arc<Spanned2<IdentString>>);

impl Ident2 {
    // pub fn new_without_span(ident: &str) -> Self {
    //     Self(Arc::new(Spanned2::new(IdentString(ident.into()),
    //         span: None,
    //     }))
    // }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub fn as_ident_str(&self) -> &IdentString {
        &self.0
    }
}

impl Hash for Ident2 {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.inner().hash(state);
    }
}

impl PartialEq for Ident2 {
    fn eq(&self, other: &Self) -> bool {
        self.0.inner() == other.0.inner()
    }
}
impl Eq for Ident2 {}

impl Display for Ident2 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0.inner())
    }
}

impl From<&syn::Ident> for Ident2 {
    fn from(value: &syn::Ident) -> Self {
        Self(Arc::new(Spanned2::new(
            IdentString(value.to_string().into()),
            value.span().into(),
        )))
    }
}

impl PartialEq<Ident2> for syn::Ident {
    fn eq(&self, other: &Ident2) -> bool {
        self == other.as_str()
    }
}

impl Deref for Ident2 {
    type Target = IdentString;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Generic wrapper that attaches a `Span2` to any `Send` value.
///
/// `Deref<Target = T>` gives transparent access to the wrapped value.
#[derive(Clone)]
pub struct Spanned2<T> {
    value: T,
    span: Span2,
}

impl<T> Spanned2<T> {
    pub fn new(value: T, span: Span2) -> Self {
        Self { value, span }
    }

    #[expect(dead_code)]
    pub fn span(&self) -> &Span2 {
        &self.span
    }

    pub fn inner(&self) -> &T {
        &self.value
    }

    // pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Spanned2<U> {
    //     Spanned2 {
    //         value: f(self.value),
    //         span: self.span,
    //     }
    // }
}

impl<T> Deref for Spanned2<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T: Debug> Debug for Spanned2<T> {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        self.value.fmt(f)
    }
}
