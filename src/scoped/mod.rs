//! The syntax tree with its scopes attached.
//!
//! [Scope initialization](crate::init_scopes) walks the `syn` tree once, creating a [`Scope`]
//! for every construct that opens one and attaching it to the node in the same step. Every
//! later stage uses this representation.
//!
//! # Spans, not nodes
//!
//! A node carries a [`Span`] and the handful of small fields its analysis reads -- an
//! operator, a member, a label -- and no `syn` node of its own. A `syn::ExprBinary` owns its
//! operands, so keeping one per node would copy each body once per level of nesting; this
//! tree is built eagerly for every body in every package, almost none of which is ever
//! analysed, so that cost would be paid over the whole packages. Spans keep it
//! linear in the size of the source.
//!
//! What is kept whole is only ever a leaf of the *expression* tree, and so costs one copy
//! each rather than one per level: a literal, a path, a type, a pattern, a `[_; N]` length,
//! a macro's unparsed body. The single exception is noted on [`ExprKind::Try`].
//!
//! Spans are built the same way, by [`build`]: `Spanned::span` materializes a node's entire
//! token stream to find its first and last token, which would reintroduce the same cost in
//! token form, so an interior node is spanned by joining the spans of the children already
//! built and its own delimiter tokens.
//!
//! [`Scope`]: crate::scope::Scope

mod build;

pub use self::build::{build_block, build_expr};

use {
    crate::{FastIndexMap, scope_path::ScopePath},
    proc_macro2::Span,
    serde::{Deserialize, Serialize},
    serde_rc::SerdeRc,
    std::sync::Arc,
    syn::{Ident, Token, punctuated::Punctuated},
};

/// An expression with assigned scope paths.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Expr {
    /// The span of the whole expression, used for diagnostics.
    pub span: Span,
    pub kind: ExprKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ExprKind {
    Array {
        elements: Vec<Expr>,
    },
    Assign {
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Binary {
        op: syn::BinOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    /// `{ .. }`, `unsafe { .. }` and `const { .. }`.
    ///
    /// A block in an expression position opens a scope of its own. A function body does not:
    /// `syn` represents it as a block, but its contents belong directly to the function
    /// scope, so a body is a [`Block`] with no scope beside it.
    Block {
        label: Option<syn::Label>,
        /// Whether this is an `unsafe { .. }` block, inside which unsafe operations are
        /// allowed.
        is_unsafe: bool,
        scope: ScopePath,
        block: Block,
    },
    Break {
        label: Option<syn::Lifetime>,
        value: Option<Box<Expr>>,
    },
    Call {
        /// Span of the callee, which is what a failure to resolve the call points at.
        func_span: Span,
        callable: Box<Expr>,
        arguments: Vec<Expr>,
    },
    Cast {
        ty: syn::Type,
        ty_span: Span,
        as_span: Span,
        base: Box<Expr>,
    },
    Continue {
        label: Option<syn::Lifetime>,
    },
    FieldAccess {
        member: syn::Member,
        base_span: Span,
        base: Box<Expr>,
    },
    /// `for p in e { .. }`.
    ///
    /// The iterable is evaluated before the pattern binds anything, so it belongs to the
    /// enclosing scope; `scope` holds the pattern and the body.
    ForLoop {
        label: Option<syn::Label>,
        iterator: Box<Expr>,
        scope: ScopePath,
        #[serde(with = "serde_rc")]
        pat: Arc<syn::Pat>,
        body: Block,
    },
    Group {
        inner: Box<Expr>,
    },
    /// `if c { .. } else ..`, where `c` may be a `let` or a chain containing some.
    ///
    /// `scope` holds the condition -- every link of it, patterns included -- and the then
    /// branch. The `else` branch belongs to the enclosing scope, and gets a scope of its own
    /// if it is a block.
    If {
        scope: ScopePath,
        condition: Condition,
        then: Block,
        else_: Option<Box<Expr>>,
    },
    Index {
        /// Span of the opening bracket, which is where an indexing failure is reported.
        bracket_span: Span,
        base: Box<Expr>,
        index: Box<Expr>,
    },
    Literal {
        /// Kept whole: a literal is a leaf, and its text is parsed again at execution time.
        lit: syn::Lit,
    },
    /// The body of a `loop`, which is a block scope like any other.
    Loop {
        label: Option<syn::Label>,
        scope: ScopePath,
        body: Block,
    },
    /// An invocation of a macro that expansion left in place: one the interpreter does not
    /// implement yet. Analysis rejects it without looking inside.
    Macro {
        #[serde(with = "serde_rc")]
        mac: Arc<syn::Macro>,
    },
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<Arm>,
    },
    MethodCall {
        method: Ident,
        turbofish: Option<syn::AngleBracketedGenericArguments>,
        receiver: Box<Expr>,
        arguments: Vec<Expr>,
    },
    Parenthesized {
        inner: Box<Expr>,
    },
    Path {
        /// Kept whole: a path expression is a leaf, and resolution needs all of it.
        #[serde(with = "serde_rc")]
        path: Arc<syn::ExprPath>,
    },
    /// `start..end`, or `start..=end` with `is_inclusive` set. Either bound may be absent,
    /// except the end of an inclusive range.
    Range {
        start: Option<Box<Expr>>,
        end: Option<Box<Expr>>,
        is_inclusive: bool,
    },
    /// `&base` or `&mut base`, or with `is_raw` set, `&raw const base` or `&raw mut base`.
    Reference {
        is_mutable: bool,
        is_raw: bool,
        base: Box<Expr>,
    },
    /// `[value; len]`.
    ///
    /// `len` is not a sub-expression: it is a const argument, evaluated by
    /// [`evaluate_const_param_expr`] rather than turned into a typed expression, and that
    /// resolves paths in the enclosing scope. So nothing inside it opens a scope.
    ///
    /// [`evaluate_const_param_expr`]: crate::definitions::evaluate_const_param_expr
    Repeat {
        len: syn::Expr,
        value: Box<Expr>,
    },
    Return {
        value: Option<Box<Expr>>,
    },
    StructOrVariant {
        qself: Option<syn::QSelf>,
        path: syn::Path,
        fields: Vec<FieldValue>,
        rest: Option<Box<Expr>>,
    },
    /// `e?`, with the scopes of the two match arms it desugars into.
    ///
    /// The desugaring itself needs trait lookups and types, so it stays in analysis -- but
    /// its *shape* is fixed by the syntax, and that is all a scope needs. Building the
    /// scopes here is what makes the generated arms ordinary arms: they are scoped like
    /// source-written ones, by the stage that scopes everything else.
    Try {
        question_span: Span,
        base_span: Span,
        base: Box<Expr>,
    },
    Tuple {
        fields: Vec<Expr>,
    },
    Unary {
        op: syn::UnOp,
        base: Box<Expr>,
    },
    /// `while c { .. }`, where `c` may be a `let` or a chain containing some. `scope` holds
    /// both the condition and the body.
    While {
        label: Option<syn::Label>,
        /// Span of the `while` keyword, which the `break` lowering is attributed to.
        while_span: Span,
        scope: ScopePath,
        condition: Condition,
        body: Block,
    },
    /// `|a| ..`, whose scope holds the closure's parameters and body.
    ///
    /// Analysis does not handle closures yet, so `body` is built but never analysed. The
    /// scope is still created: a closure is one of the constructs that opens one, and when
    /// closures land its body is a separately analysed body rooted here.
    Closure {
        scope: ScopePath,
        move_: Option<Token![move]>,
        arguments: Punctuated<syn::Pat, Token![,]>,
        return_type: syn::ReturnType,
        body: Box<Expr>,
        #[serde(with = "serde_rc")]
        spans: Arc<ClosureSpans>,
    },
    /// A `let` that is not a link of an `if` or `while` condition, where it is not an
    /// expression at all: `(let p = e)`, `a || let p = e`, `x = let p = e`.
    ///
    /// Like [`ExprKind::Unsupported`], it gets no scopes inside it.
    MisplacedLet,
    /// A construct analysis rejects.
    ///
    /// No scopes are created inside it: analysis stops at the node, so anything further in
    /// would be a scope nothing could ever enter.
    Unsupported(UnsupportedExpr),
}

/// Which unsupported construct a [`ExprKind::Unsupported`] stands for.
///
/// Named per kind rather than collapsed into one, because these are the constructs a user is
/// most likely to reach for, and "unsupported async" says more than "unsupported expression".
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum UnsupportedExpr {
    Async,
    Await,
    Infer,
    LetGuard,
    TryBlock,
    Yield,
    Other,
}

impl UnsupportedExpr {
    pub fn description(self) -> &'static str {
        match self {
            Self::Async => "async",
            Self::Await => "await",
            Self::Infer => "inferred value outside a const generic argument",
            Self::LetGuard => "`let` in a match guard",
            Self::TryBlock => "unstable try block",
            Self::Yield => "unstable yield expression",
            Self::Other => "expression",
        }
    }
}

/// The condition of an `if` or a `while`: links joined by `&&`, evaluated left to right.
///
/// `syn` has no node for this: `if let p = e && c` is an `ExprIf` whose condition is an
/// `&&` with an `Expr::Let` operand. It is split into links here so that analysis does not
/// have to look inside the condition to find the patterns. A condition with no `let` in it
/// is a single [`Subcondition::Bool`] holding the whole expression, `&&`s included.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Condition {
    // Subconditions are joined by `&&`, i.e. they all must be true for a condition to be true.
    pub items: Vec<Subcondition>,
}

/// One operand of the `&&` chain a [`Condition`] is.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Subcondition {
    Bool(Expr),
    /// `let pat = scrutinee`. The pattern's bindings are in scope for the subconditions after this
    /// one, but not for the current scrutinee.
    Let {
        #[serde(with = "serde_rc")]
        pat: Arc<syn::Pat>,
        scrutinee: Expr,
    },
}

/// A match arm. `scope` holds the pattern's bindings, the guard and the body.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Arm {
    pub span: Span,
    pub scope: ScopePath,
    #[serde(with = "serde_rc")]
    pub pat: Arc<syn::Pat>,
    pub guard: Option<Expr>,
    pub body: Expr,
}

/// One field of a struct or variant literal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldValue {
    pub span: Span,
    pub member: syn::Member,
    pub value: Expr,
}

/// A braced block.
///
/// Carries no scope of its own: whether a block opens one depends on where it sits, so the
/// construct that owns it holds the scope. [`ExprKind::Block`] and the loop bodies open one;
/// a function body does not.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Block {
    pub span: Span,
    /// Span of the closing brace, which is what the `()` of a block without a tail
    /// expression is attributed to.
    pub close_brace: Span,
    pub statements: Vec<Stmt>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Stmt {
    Local(Box<Local>),
    Expr {
        expr: Box<Expr>,
        /// Whether the statement ends in a semicolon, which is all analysis asks: a block
        /// takes its value from a final expression without one.
        semi_token: Option<Token![;]>,
    },
}

/// The associated items of an `impl` block or a `trait`, with the scope each one opens and
/// the body each one carries.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct AssociatedItems {
    fns: FastIndexMap<Ident, AssociatedFn>,
    consts: FastIndexMap<Ident, SerdeRc<Arc<Expr>>>,
}

/// An associated function, and the scope its arguments and body belong to.
#[derive(Debug, Serialize, Deserialize)]
pub struct AssociatedFn {
    pub scope: ScopePath,
    /// `None` for a trait method declared without a default implementation.
    #[serde(with = "serde_rc")]
    pub body: Option<Arc<Block>>,
}

impl AssociatedItems {
    pub fn add_fn(&mut self, ident: Ident, scope: ScopePath, body: Option<Block>) {
        let body = AssociatedFn {
            scope,
            body: body.map(Arc::new),
        };
        self.fns.insert(ident, body);
    }

    pub fn add_const(&mut self, ident: Ident, body: Expr) {
        self.consts.insert(ident, SerdeRc(Arc::new(body)));
    }

    pub fn fn_(&self, ident: &Ident) -> Option<&AssociatedFn> {
        self.fns.get(ident)
    }

    pub fn const_(&self, ident: &Ident) -> Option<&Arc<Expr>> {
        self.consts.get(ident).map(|body| &body.0)
    }
}

/// An `impl` block, with the scope it opens and the items inside it.
///
/// Scope initialization collects these into
/// [`Package::pending_impl_blocks`](crate::package::Package::add_pending_impl_block) so that
/// registration reads each block's scope off the node instead of re-deriving it from the
/// block's syntax.
#[derive(Debug)]
pub struct ImplBlock {
    pub syn: Arc<syn::ItemImpl>,
    pub scope: ScopePath,
    /// Shared so that the registered `impl` can keep it once this collection is dropped.
    pub items: Arc<AssociatedItems>,
}

/// A `let` statement.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Local {
    pub span: Span,
    /// The bound pattern, which may be a `Pat::Type` carrying the type ascription.
    #[serde(with = "serde_rc")]
    pub pat: Arc<syn::Pat>,
    pub init: Option<Expr>,
    /// The `else` block of a `let ... else`.
    pub diverge: Option<Expr>,
    /// Whether this is a `super let`: see [`SUPER_LET_ATTRIBUTE`].
    pub is_super: bool,
}

/// The attribute that makes a `let` a `super let`.
///
/// The variables of a `super let` outlive the block they are declared in: they last as
/// long as a temporary of the last expression of block. `rustc` has the
/// (unstable) syntax `super let` for it, which the expansions of its built-in macros use
/// and which cannot be parsed here yet. The expansions written here say it with this
/// attribute instead.
pub const SUPER_LET_ATTRIBUTE: &str = "rintr_super_let";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClosureSpans {
    pub full: Span,
    pub move_: Option<Token![move]>,
    pub or1_token: Token![|],
    pub or2_token: Token![|],
    pub arguments: Span,
    pub return_type: Span,
}
