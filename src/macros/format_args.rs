//! The `format_args!` expansion: a format string and its arguments become a
//! `core::fmt::Arguments`.
//!
//! An `Arguments` is a byte template encoding the literal text and the placeholders, plus an
//! array of `fmt::rt::Argument` values -- one per pair of argument and formatting function
//! the template refers to. `rustc` lowers this macro itself, after parsing, so
//! `-Zunpretty=expanded` leaves every invocation in the bundled `core`/`alloc` untouched.
//!
//! Three sources of truth for the encoding, in order of directness:
//!
//! * the specification in the comment above `struct Arguments` in `core/src/fmt/mod.rs`,
//!   together with `core::fmt::write`, which decodes it;
//! * the bytes `rustc` actually built, read back out of a real `fmt::Arguments` by
//!   transmuting it to a shadow of its private representation. `rustc_template` in this
//!   module's tests does that, so the tests below check against the host toolchain --
//!   which `rust-toolchain.toml` pins to the one the bundle is built from;
//! * `RUSTC_BOOTSTRAP=1 rustc --edition=2024 -Zunpretty=hir -Zunstable-options -`, which
//!   prints the lowering for a whole file of cases at once.
//!
//! One deliberate difference from `rustc`: slots are ordered by argument, not by first use.
//! `rustc` orders them by first use so that placeholders consume slots in sequence and the
//! template needs no explicit indices, and keeps evaluation in source order by binding the
//! arguments to a tuple first -- with `super let`, which is not syntax we can emit. A slot
//! per argument in source order needs no binding at all: the array literal evaluates each
//! `&argument` once, in source order. The cost is an `arg_index` field wherever a
//! placeholder reaches backwards, which the decoder reads either way; the two encodings
//! agree byte-for-byte on everything else, which is what makes the oracle above useful.
//!
//! What `super let` also buys `rustc` is a temporary that outlives the block it is written
//! in. A slot per argument needs no binding, so the expansion has nothing to escape and can
//! be one expression. The call of the `unsafe fn` `Arguments::new` is wrapped in
//! `unsafe { .. }`, and since that block would end a temporary scope at its own brace, the
//! template and the argument array are built outside it, as the scrutinee of a `match`. What
//! is left of the gap is lifetime extension: the template and the argument array are
//! ordinary temporaries of the statement they appear in, so an `Arguments` handed straight
//! to something that consumes it is fine, while one bound with `let` and used in a later
//! statement refers to temporaries already dropped. This limitation can be removed in the future.

#[cfg(test)]
mod tests;

use {
    crate::{
        Error, ErrorId, ErrorLevel, Result, WithErrSpan, bail,
        error::{Context, unsupported},
    },
    proc_macro2::{Ident, Literal, Span, TokenStream},
    quote::quote_spanned,
    std::{collections::HashMap, fmt::Display, mem, ops::Range},
    syn::{Token, parse::Parser as _},
};

/// Bit fields of `core::fmt::FormattingOptions::flags`. The fill character occupies the low
/// 21 bits; `0` and `+` do not imply an alignment, the formatter decides that.
const SIGN_PLUS_FLAG: u32 = 1 << 21;
const SIGN_MINUS_FLAG: u32 = 1 << 22;
const ALTERNATE_FLAG: u32 = 1 << 23;
const SIGN_AWARE_ZERO_PAD_FLAG: u32 = 1 << 24;
const DEBUG_LOWER_HEX_FLAG: u32 = 1 << 25;
const DEBUG_UPPER_HEX_FLAG: u32 = 1 << 26;
const WIDTH_FLAG: u32 = 1 << 27;
const PRECISION_FLAG: u32 = 1 << 28;
const ALIGN_LEFT: u32 = 0 << 29;
const ALIGN_RIGHT: u32 = 1 << 29;
const ALIGN_CENTER: u32 = 2 << 29;
const ALIGN_UNKNOWN: u32 = 3 << 29;

/// `FormattingOptions::new()`: pad with spaces, and leave the alignment to the formatter. A
/// placeholder whose flags are these carries no flags field at all.
const DEFAULT_FLAGS: u32 = ' ' as u32 | ALIGN_UNKNOWN;

/// Template bytes. A placeholder's low six bits say which of its fields follow.
const TEMPLATE_END: u8 = 0x00;
const LONG_LITERAL: u8 = 0x80;
const PLACEHOLDER: u8 = 0xC0;
const HAS_FLAGS: u8 = 1;
const HAS_WIDTH: u8 = 2;
const HAS_PRECISION: u8 = 4;
const HAS_ARG_INDEX: u8 = 8;
const WIDTH_IS_SLOT: u8 = 16;
const PRECISION_IS_SLOT: u8 = 32;

/// The longest literal run the single-byte length form can hold.
const MAX_SHORT_LITERAL: usize = 0x7F;
/// The longest literal run one piece can hold, from the `u16` length of the long form.
const MAX_LITERAL: usize = u16::MAX as usize;

/// The `fmt::rt::Argument` constructor a placeholder needs.
///
/// This is also what decides whether two placeholders share a slot: a slot is a value paired
/// with a formatting function, so `{0:?}` and `{0:x?}` share one -- the hex hint is a flag,
/// not a different function -- while `{0:?}` and `{0}` do not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Formatter {
    Display,
    Debug,
    Octal,
    LowerHex,
    UpperHex,
    Binary,
    LowerExp,
    UpperExp,
    Pointer,
}

impl Formatter {
    fn constructor(self) -> &'static str {
        match self {
            Formatter::Display => "new_display",
            Formatter::Debug => "new_debug",
            Formatter::Octal => "new_octal",
            Formatter::LowerHex => "new_lower_hex",
            Formatter::UpperHex => "new_upper_hex",
            Formatter::Binary => "new_binary",
            Formatter::LowerExp => "new_lower_exp",
            Formatter::UpperExp => "new_upper_exp",
            Formatter::Pointer => "new_pointer",
        }
    }
}

/// What one slot of the argument array holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    /// A value, and the function that formats it.
    Value(Formatter),
    /// A `usize` standing in for a dynamic width or precision. One per argument is enough:
    /// a count slot carries no formatting, so a width and a precision can share it.
    Count,
}

/// A width or a precision: either written down, or taken from an argument.
#[derive(Debug, Clone, Copy)]
enum Count {
    Given(u16),
    /// Index into [`FormatArgs::arguments`]; becomes a slot index when the template is
    /// encoded.
    Argument(usize),
}

#[derive(Debug)]
struct Placeholder {
    /// Index into [`FormatArgs::arguments`].
    argument: usize,
    formatter: Formatter,
    flags: u32,
    width: Option<Count>,
    precision: Option<Count>,
}

#[derive(Debug)]
enum Piece {
    Literal(String),
    Placeholder(Placeholder),
}

#[derive(Debug)]
struct FormatArg {
    name: Option<Ident>,
    expr: syn::Expr,
    span: Span,
    /// How the placeholders refer to this argument, in the order they first did. Usually one
    /// entry; more than one means the argument is formatted two ways, or is both formatted
    /// and used as a count.
    slots: Vec<Slot>,
    /// Whether the argument was written out rather than captured from the format string. An
    /// unused written argument is an error; an unused capture cannot arise.
    explicit: bool,
}

#[derive(Debug)]
struct FormatArgs {
    arguments: Vec<FormatArg>,
    pieces: Vec<Piece>,
}

/// Expand one `format_args!` invocation.
pub fn expand(macro_: &syn::Macro, span: Span) -> Result<TokenStream> {
    let (literal, arguments) = parse_input(macro_)?;
    let format_args = parse_format_string(&literal, arguments)?;

    // No placeholders: the whole format string is one literal, and `Arguments` has a
    // representation for exactly that -- the only one allowed in a const context.
    let literal_only = match format_args.pieces.as_slice() {
        [] => Some(String::new()),
        [Piece::Literal(text)] => Some(text.clone()),
        _ => None,
    };
    if let Some(text) = literal_only {
        return Ok(quote_spanned! { span =>
            ::core::fmt::Arguments::from_str(#text)
        });
    }

    let template = encode(&format_args);
    Ok(emit(&format_args, &template, span))
}

/// Split the macro body into the format string and the arguments after it.
fn parse_input(macro_: &syn::Macro) -> Result<(syn::LitStr, Vec<FormatArg>)> {
    // Parsed by hand rather than with `Punctuated::parse_terminated` for the spans:
    // `ParseStream::span` is the next token's, so each argument's span comes for free, while
    // recovering it afterwards would mean materializing the expression's token stream.
    let parser = |input: syn::parse::ParseStream<'_>| -> syn::Result<Vec<(Span, syn::Expr)>> {
        let mut inputs = Vec::new();
        while !input.is_empty() {
            let span = input.span();
            inputs.push((span, input.parse()?));
            if input.is_empty() {
                break;
            }
            input.parse::<Token![,]>()?;
        }
        Ok(inputs)
    };
    let inputs = parser
        .parse2(macro_.tokens.clone())
        .context(ErrorLevel::Detailed, "failed to parse format_args! input")
        .with_err_span(macro_)?;

    let mut inputs = inputs.into_iter();
    let Some((_, first)) = inputs.next() else {
        bail!(Error::new(
            ErrorId::InvalidFormatString,
            macro_,
            "`format_args!` requires a format string",
            "missing format string",
            ErrorLevel::Detailed,
        ));
    };
    let literal = match first {
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(literal),
            ..
        }) => literal,
        // `rustc` needs the format string in hand to lower the macro at all, so a
        // non-literal is a hard error there too rather than something to defer.
        other => bail!(unsupported(
            &other,
            "`format_args!` with a format string that is not a literal",
            ErrorLevel::Detailed,
        )),
    };

    let mut arguments: Vec<FormatArg> = Vec::new();
    for (span, input) in inputs {
        // `name = value` parses as an assignment, and a bare assignment is not a legal
        // argument, so there is nothing to disambiguate against.
        let (name, expr) = if let syn::Expr::Assign(assign) = &input
            && let syn::Expr::Path(path) = &*assign.left
            && let Some(name) = path.path.get_ident().cloned()
        {
            if let Some(previous) = arguments
                .iter()
                .find(|arg| arg.name.as_ref() == Some(&name))
            {
                bail!(
                    Error::new(
                        ErrorId::InvalidFormatString,
                        &name,
                        format!("duplicate argument named `{name}`"),
                        "declared twice",
                        ErrorLevel::Detailed,
                    )
                    .with_details(&[crate::error::ErrorDetail::new(
                        ErrorId::InvalidFormatString,
                        &previous.span,
                        "first declared here",
                        None,
                        ErrorLevel::Detailed,
                    )])
                );
            }
            (Some(name), (*assign.right).clone())
        } else {
            if let Some(previous) = arguments.iter().rev().find_map(|arg| arg.name.as_ref()) {
                bail!(Error::new(
                    ErrorId::InvalidFormatString,
                    &span,
                    format!(
                        "positional arguments cannot follow named arguments, \
                        and `{previous}` is named"
                    ),
                    "positional argument after a named one",
                    ErrorLevel::Detailed,
                ));
            }
            (None, input)
        };

        arguments.push(FormatArg {
            name,
            expr,
            span,
            slots: Vec::new(),
            explicit: true,
        });
    }
    Ok((literal, arguments))
}

/// The format string's grammar, and the arguments it resolves against.
struct FormatStringParser<'a> {
    /// The format string with its escapes already undone, which is what the placeholders
    /// index into and what ends up in the template.
    text: &'a str,
    /// Byte offset into [`Self::text`].
    pos: usize,
    literal: &'a syn::LitStr,
    /// The literal's token and its opening delimiter's length, when offsets into
    /// [`Self::text`] line up with offsets into the source. See [`Self::span`].
    source: Option<(Literal, usize)>,
    arguments: Vec<FormatArg>,
    /// Where the named arguments sit in [`Self::arguments`].
    name_to_index: HashMap<String, usize>,
    /// The argument an unindexed placeholder takes next.
    next_argument: usize,
    pieces: Vec<Piece>,
}

fn parse_format_string(literal: &syn::LitStr, arguments: Vec<FormatArg>) -> Result<FormatArgs> {
    let text = literal.value();
    let name_to_index = arguments
        .iter()
        .enumerate()
        .filter_map(|(index, argument)| Some((argument.name.as_ref()?.to_string(), index)))
        .collect();
    let token = literal.token();
    let repr = token.to_string();
    // `Literal::subspan` indexes the literal's source text while `text` has had its escapes
    // undone, so an offset means the same thing in both only when there was nothing to undo.
    // Comparing lengths is enough to tell: unescaping never grows a literal.
    let open = opening_delimiter_len(&repr);
    let close = if open == 1 { 1 } else { open - 1 };
    let source = (repr.len() == open + text.len() + close).then(|| (token.clone(), open));

    let mut parser = FormatStringParser {
        text: &text,
        pos: 0,
        literal,
        source,
        arguments,
        name_to_index,
        next_argument: 0,
        pieces: Vec::new(),
    };
    parser.parse()?;
    parser.check_arguments_are_used()?;
    Ok(FormatArgs {
        arguments: parser.arguments,
        pieces: parser.pieces,
    })
}

/// Length of a string literal's opening delimiter: `"` is 1, `r#"` is 3.
fn opening_delimiter_len(repr: &str) -> usize {
    match repr.strip_prefix('r') {
        Some(rest) => 2 + (rest.len() - rest.trim_start_matches('#').len()),
        None => 1,
    }
}

impl FormatStringParser<'_> {
    /// A span for a range of the format string, falling back to the whole literal when the
    /// text and the source do not line up (see [`Self::source`]). The caller's message has
    /// to stand on its own either way, so it names the placeholder it is talking about.
    fn span(&self, range: Range<usize>) -> Span {
        self.source
            .as_ref()
            .and_then(|(token, open)| token.subspan(open + range.start..open + range.end))
            .unwrap_or_else(|| self.literal.span().clone())
    }

    fn error(&self, range: Range<usize>, message: impl Display) -> Error {
        Error::new(
            ErrorId::InvalidFormatString,
            &self.span(range),
            message,
            "invalid format string",
            ErrorLevel::Detailed,
        )
    }

    fn rest(&self) -> &str {
        &self.text[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    /// Consume `c` if it is next.
    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.pos += c.len_utf8();
            true
        } else {
            false
        }
    }

    fn parse(&mut self) -> Result<()> {
        let mut literal = String::new();
        while let Some(c) = self.peek() {
            match c {
                '{' => {
                    self.pos += 1;
                    if self.eat('{') {
                        literal.push('{');
                        continue;
                    }
                    if !literal.is_empty() {
                        self.pieces.push(Piece::Literal(mem::take(&mut literal)));
                    }
                    let placeholder = self.parse_placeholder()?;
                    self.pieces.push(Piece::Placeholder(placeholder));
                }
                '}' => {
                    self.pos += 1;
                    if self.eat('}') {
                        literal.push('}');
                        continue;
                    }
                    bail!(self.error(
                        self.pos - 1..self.pos,
                        "unmatched `}` in format string; a literal `}` is written `}}`",
                    ));
                }
                _ => {
                    self.pos += c.len_utf8();
                    literal.push(c);
                }
            }
        }
        if !literal.is_empty() {
            self.pieces.push(Piece::Literal(literal));
        }
        Ok(())
    }

    /// Everything between `{` and `}`, the opening brace already consumed.
    fn parse_placeholder(&mut self) -> Result<Placeholder> {
        let start = self.pos;
        let argument = self.parse_argument_reference(start)?;
        let mut placeholder = if self.eat(':') {
            self.parse_spec(start)?
        } else {
            Placeholder {
                // Filled in below: the value takes its argument after any count does, so that
                // `{:.*}` numbers its slots the way `rustc` does.
                argument: 0,
                formatter: Formatter::Display,
                flags: DEFAULT_FLAGS,
                width: None,
                precision: None,
            }
        };
        if !self.eat('}') {
            bail!(self.error(
                start - 1..self.pos,
                "unterminated `{` in format string; \
                 a literal `{` is written `{{`",
            ));
        }
        placeholder.argument = match argument {
            Some(argument) => argument,
            None => self.take_next_argument(start..self.pos)?,
        };
        // The value claims its slot before the counts claim theirs, which is the order
        // `rustc` numbers them in -- it matters when one argument supplies both, as the
        // single argument of `{:0$}` does.
        let range = start..self.pos;
        self.use_argument(
            placeholder.argument,
            Slot::Value(placeholder.formatter),
            range.clone(),
        )?;
        for count in [placeholder.width, placeholder.precision] {
            if let Some(Count::Argument(argument)) = count {
                self.use_argument(argument, Slot::Count, range.clone())?;
            }
        }
        Ok(placeholder)
    }

    /// The `0` of `{0}` or the `name` of `{name}`, if either is there.
    fn parse_argument_reference(&mut self, start: usize) -> Result<Option<usize>> {
        if let Some(index) = self.parse_integer() {
            let index = usize::try_from(index)
                .map_err(|_| self.error(start..self.pos, "argument index is too large"))?;
            return Ok(Some(self.positional_argument(index, start..self.pos)?));
        }
        match self.parse_name() {
            Some(name) => Ok(Some(self.named_argument(&name, start..self.pos)?)),
            None => Ok(None),
        }
    }

    /// `[[fill]align][sign]['#']['0'][width]['.' precision][type]`, the `:` consumed.
    ///
    /// Returns the formatting function and the `x?`/`X?` flags, which the caller needs after
    /// the counts have claimed their arguments.
    fn parse_spec(&mut self, start: usize) -> Result<Placeholder> {
        let mut flags = DEFAULT_FLAGS;

        // The fill is any character at all, so it is only a fill if an alignment follows it.
        let mut chars = self.rest().chars();
        let first = chars.next();
        let second = chars.next();
        if let (Some(fill), Some(align)) = (first, second)
            && let Some(bits) = align_bits(align)
        {
            self.pos += fill.len_utf8() + align.len_utf8();
            flags = flags & !(ALIGN_UNKNOWN | 0x1F_FFFF) | bits | fill as u32;
        } else if let Some(bits) = first.and_then(align_bits) {
            self.pos += 1;
            flags = flags & !ALIGN_UNKNOWN | bits;
        }

        if self.eat('+') {
            flags |= SIGN_PLUS_FLAG;
        } else if self.eat('-') {
            flags |= SIGN_MINUS_FLAG;
        }
        if self.eat('#') {
            flags |= ALTERNATE_FLAG;
        }
        // A leading `0` is the zero-pad flag -- unless a `$` follows, in which case it was
        // the index of the argument the width comes from and `{:0$}` carries no flag at all.
        // `{:01$x}` is both: the flag, and then `1$` as the width.
        let before_zero = self.pos;
        if self.eat('0') {
            if self.peek() == Some('$') {
                self.pos = before_zero;
            } else {
                flags |= SIGN_AWARE_ZERO_PAD_FLAG;
            }
        }

        let width = self.parse_count(start)?;
        if width.is_some() {
            flags |= WIDTH_FLAG;
        }
        let precision = if self.eat('.') {
            let precision = if self.eat('*') {
                // `.*` takes the precision from the next argument and the value from the one
                // after it -- the only place the two are read out of order.
                Count::Argument(self.take_next_argument(start..self.pos)?)
            } else {
                self.parse_count(start)?
                    .ok_or_else(|| self.error(start..self.pos, "expected a precision after `.`"))?
            };
            flags |= PRECISION_FLAG;
            Some(precision)
        } else {
            None
        };

        let (formatter, debug_hex) = self.parse_formatter(start)?;
        flags |= debug_hex;

        Ok(Placeholder {
            // Filled in later: the value takes its argument after any count does, so that
            // `{:.*}` numbers its slots the way `rustc` does.
            argument: 0,
            formatter,
            flags,
            width,
            precision,
        })
    }

    /// A width or precision: `5`, `5$`, or `name$`.
    fn parse_count(&mut self, start: usize) -> Result<Option<Count>> {
        if let Some(value) = self.parse_integer() {
            if self.eat('$') {
                let index = usize::try_from(value)
                    .map_err(|_| self.error(start..self.pos, "argument index is too large"))?;
                let argument = self.positional_argument(index, start..self.pos)?;
                return Ok(Some(Count::Argument(argument)));
            }
            let value = u16::try_from(value).map_err(|_| {
                self.error(
                    start..self.pos,
                    format!("a width or precision of {value} does not fit in a `u16`"),
                )
            })?;
            return Ok(Some(Count::Given(value)));
        }
        // `name$` only: a bare name here would be the formatting trait.
        let saved = self.pos;
        if let Some(name) = self.parse_name() {
            if self.eat('$') {
                let argument = self.named_argument(&name, start..self.pos)?;
                return Ok(Some(Count::Argument(argument)));
            }
            self.pos = saved;
        }
        Ok(None)
    }

    /// The trailing type of a spec, and the `x?`/`X?` flags that come with it.
    fn parse_formatter(&mut self, start: usize) -> Result<(Formatter, u32)> {
        if self.eat('?') {
            return Ok((Formatter::Debug, 0));
        }
        let saved = self.pos;
        let Some(name) = self.parse_name() else {
            return Ok((Formatter::Display, 0));
        };
        // `x?` and `X?` are `Debug` with a hint, not functions of their own.
        if (name == "x" || name == "X") && self.eat('?') {
            let flag = if name == "x" {
                DEBUG_LOWER_HEX_FLAG
            } else {
                DEBUG_UPPER_HEX_FLAG
            };
            return Ok((Formatter::Debug, flag));
        }
        let formatter = match name.as_str() {
            "o" => Formatter::Octal,
            "x" => Formatter::LowerHex,
            "X" => Formatter::UpperHex,
            "b" => Formatter::Binary,
            "e" => Formatter::LowerExp,
            "E" => Formatter::UpperExp,
            "p" => Formatter::Pointer,
            _ => {
                self.pos = saved;
                bail!(self.error(
                    start..self.text.len().min(self.pos + name.len()),
                    format!("unknown format trait `{name}`"),
                ));
            }
        };
        Ok((formatter, 0))
    }

    fn parse_integer(&mut self) -> Option<u64> {
        let digits = self
            .rest()
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(self.rest().len());
        if digits == 0 {
            return None;
        }
        let value = self.rest()[..digits].parse().ok();
        self.pos += digits;
        value
    }

    /// An identifier, which a placeholder uses as an argument name or a trait name.
    fn parse_name(&mut self) -> Option<String> {
        let rest = self.rest();
        let mut end = 0;
        for (offset, c) in rest.char_indices() {
            let first = offset == 0;
            if c == '_' || c.is_alphabetic() || (!first && c.is_numeric()) {
                end = offset + c.len_utf8();
            } else {
                break;
            }
        }
        if end == 0 {
            return None;
        }
        let name = rest[..end].to_owned();
        self.pos += end;
        Some(name)
    }

    /// The argument `{}` takes next.
    fn take_next_argument(&mut self, range: Range<usize>) -> Result<usize> {
        let index = self.next_argument;
        self.next_argument += 1;
        self.positional_argument(index, range)
    }

    fn positional_argument(&self, index: usize, range: Range<usize>) -> Result<usize> {
        if index >= self.arguments.len() {
            let count = self.arguments.len();
            bail!(self.error(
                range,
                match count {
                    0 => "this placeholder refers to an argument, but none were given".to_owned(),
                    1 => format!(
                        "this placeholder refers to argument {index}, \
                         but only 1 argument was given"
                    ),
                    _ => format!(
                        "this placeholder refers to argument {index}, \
                         but only {count} arguments were given"
                    ),
                },
            ));
        }
        Ok(index)
    }

    /// `{name}`: a written-out `name = value`, or else a capture of the local called `name`.
    fn named_argument(&mut self, name: &str, range: Range<usize>) -> Result<usize> {
        if let Some(index) = self.name_to_index.get(name) {
            return Ok(*index);
        }
        // `parse_name` already accepted the shape of an identifier, but `_` alone is a
        // wildcard rather than a binding, and `Ident::new` rejects it outright.
        if name == "_" {
            bail!(self.error(range, "`_` cannot be captured by a format string"));
        }
        // The capture's span is the name inside the format string, so that "cannot find
        // value" points at the placeholder that asked for it.
        let span = self.span(range);
        let ident = Ident::new(name, span.clone());
        let index = self.arguments.len();
        self.arguments.push(FormatArg {
            name: None,
            expr: syn::Expr::Path(syn::ExprPath {
                attrs: Vec::new(),
                qself: None,
                path: ident.into(),
            }),
            span,
            slots: Vec::new(),
            explicit: false,
        });
        self.name_to_index.insert(name.to_owned(), index);
        Ok(index)
    }

    /// Record that a placeholder refers to `argument` in the way `slot` describes, and
    /// reserve a slot for it if that way is new.
    fn use_argument(&mut self, argument: usize, slot: Slot, range: Range<usize>) -> Result<()> {
        let argument = &mut self.arguments[argument];
        if argument.slots.contains(&slot) {
            return Ok(());
        }
        // A second slot means the argument expression is written twice, once per slot, and
        // Rust evaluates a macro argument once. A path or a literal can be repeated without
        // anyone being able to tell; anything else would have to be bound to a temporary
        // first, and there is nowhere to put one that outlives the `Arguments`.
        if !argument.slots.is_empty()
            && !matches!(argument.expr, syn::Expr::Path(_) | syn::Expr::Lit(_))
        {
            let span = argument.span.clone();
            bail!(
                unsupported(
                    &span,
                    "argument used by two placeholders that format it differently; \
                     bind it to a variable first",
                    ErrorLevel::Detailed,
                )
                .with_details(&[crate::error::ErrorDetail::new(
                    ErrorId::Unsupported,
                    &self.span(range),
                    "this placeholder needs a second copy of it",
                    None,
                    ErrorLevel::Detailed,
                )])
            );
        }
        argument.slots.push(slot);
        Ok(())
    }

    /// Every written-out argument has to be used, because every slot needs a formatting
    /// function and an unused argument names none.
    fn check_arguments_are_used(&self) -> Result<()> {
        for argument in &self.arguments {
            if argument.explicit && argument.slots.is_empty() {
                bail!(Error::new(
                    ErrorId::InvalidFormatString,
                    &argument.span,
                    match &argument.name {
                        Some(name) => format!("argument `{name}` is never used"),
                        None => "argument is never used".to_owned(),
                    },
                    "unused argument",
                    ErrorLevel::Detailed,
                ));
            }
        }
        Ok(())
    }
}

fn align_bits(c: char) -> Option<u32> {
    match c {
        '<' => Some(ALIGN_LEFT),
        '>' => Some(ALIGN_RIGHT),
        '^' => Some(ALIGN_CENTER),
        _ => None,
    }
}

/// A byte of the template, and whether it is literal text rather than a field.
///
/// Only text is emitted as a character literal. A flags or length byte that happened to be
/// printable would read as a character too otherwise, which is worse than reading as a
/// number -- the expansion is printed in diagnostics and in lowered-body dumps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TemplateByte {
    value: u8,
    is_text: bool,
}

impl TemplateByte {
    fn field(value: u8) -> Self {
        Self {
            value,
            is_text: false,
        }
    }

    fn text(value: u8) -> Self {
        Self {
            value,
            is_text: true,
        }
    }
}

/// Where an argument's slot sits in the flattened argument array.
fn slot_index(arguments: &[FormatArg], argument: usize, slot: Slot) -> usize {
    let before: usize = arguments[..argument]
        .iter()
        .map(|argument| argument.slots.len())
        .sum();
    let within = arguments[argument]
        .slots
        .iter()
        .position(|candidate| *candidate == slot)
        .expect("every placeholder reserved its slot while parsing");
    before + within
}

/// The byte template.
fn encode(format_args: &FormatArgs) -> Vec<TemplateByte> {
    let mut out = Vec::new();
    // The slot a placeholder with no `arg_index` field would take.
    let mut next_slot = 0;
    for piece in &format_args.pieces {
        match piece {
            Piece::Literal(text) => encode_literal(text, &mut out),
            Piece::Placeholder(placeholder) => {
                let arguments = &format_args.arguments;
                let slot = slot_index(
                    arguments,
                    placeholder.argument,
                    Slot::Value(placeholder.formatter),
                );
                let count = |count: &Count| match count {
                    Count::Given(value) => *value,
                    Count::Argument(argument) => {
                        slot_index(arguments, *argument, Slot::Count) as u16
                    }
                };
                let width = placeholder.width.as_ref().map(count);
                let precision = placeholder.precision.as_ref().map(count);

                // Every field is omitted when it carries what the decoder would assume
                // anyway: the default options, a zero width or precision, or the slot the
                // placeholder was going to take next. That a width is set at all is recorded
                // in the flags, not by the field's presence, so `{:00}` keeps its flags and
                // drops its width.
                let mut header = PLACEHOLDER;
                if placeholder.flags != DEFAULT_FLAGS {
                    header |= HAS_FLAGS;
                }
                if width.is_some_and(|width| width != 0) {
                    header |= HAS_WIDTH;
                }
                if precision.is_some_and(|precision| precision != 0) {
                    header |= HAS_PRECISION;
                }
                if slot != next_slot {
                    header |= HAS_ARG_INDEX;
                }
                if matches!(placeholder.width, Some(Count::Argument(_))) {
                    header |= WIDTH_IS_SLOT;
                }
                if matches!(placeholder.precision, Some(Count::Argument(_))) {
                    header |= PRECISION_IS_SLOT;
                }
                out.push(TemplateByte::field(header));

                // The decoder reads the fields in this order, so they are written in it.
                if header & HAS_FLAGS != 0 {
                    push_field(&mut out, &placeholder.flags.to_le_bytes());
                }
                if header & HAS_WIDTH != 0 {
                    push_field(&mut out, &width.unwrap_or_default().to_le_bytes());
                }
                if header & HAS_PRECISION != 0 {
                    push_field(&mut out, &precision.unwrap_or_default().to_le_bytes());
                }
                if header & HAS_ARG_INDEX != 0 {
                    push_field(&mut out, &(slot as u16).to_le_bytes());
                }
                next_slot = slot + 1;
            }
        }
    }
    out.push(TemplateByte::field(TEMPLATE_END));
    out
}

fn push_field(out: &mut Vec<TemplateByte>, bytes: &[u8]) {
    out.extend(bytes.iter().copied().map(TemplateByte::field));
}

/// One literal piece, split if it is longer than a piece can be.
fn encode_literal(text: &str, out: &mut Vec<TemplateByte>) {
    let mut rest = text;
    while !rest.is_empty() {
        let take = if rest.len() <= MAX_LITERAL {
            rest.len()
        } else {
            floor_char_boundary(rest, MAX_LITERAL)
        };
        let (piece, tail) = rest.split_at(take);
        if take <= MAX_SHORT_LITERAL {
            out.push(TemplateByte::field(take as u8));
        } else {
            out.push(TemplateByte::field(LONG_LITERAL));
            push_field(out, &(take as u16).to_le_bytes());
        }
        out.extend(piece.bytes().map(TemplateByte::text));
        rest = tail;
    }
}

/// The largest index at or below `index` that splits `text` between characters.
fn floor_char_boundary(text: &str, index: usize) -> usize {
    let mut index = index;
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// `match (&[..template..], &[..slots..]) { (t, s) => unsafe { Arguments::new::<N, M>(t, s) } }`.
fn emit(format_args: &FormatArgs, template: &[TemplateByte], span: Span) -> TokenStream {
    // TODO: switch to byte string literal when it's supported
    let bytes = template.iter().map(|byte| byte_literal(*byte));
    let template_len = Literal::usize_suffixed(template.len());

    let mut slots = Vec::new();
    for argument in &format_args.arguments {
        for slot in &argument.slots {
            let expr = &argument.expr;
            let constructor = match slot {
                Slot::Value(formatter) => formatter.constructor(),
                Slot::Count => "from_usize",
            };
            let constructor = Ident::new(constructor, span.clone());
            slots.push(quote_spanned! { span =>
                ::core::fmt::rintr_rt::Argument::#constructor(&(#expr))
            });
        }
    }
    let slots_len = Literal::usize_suffixed(slots.len());

    // The template and the slot array are the scrutinee of a `match` rather than arguments
    // written inside the `unsafe` block: a block is a terminating temporary scope, so they
    // would be dropped at its closing brace while the `Arguments` built from them still
    // points into both. A scrutinee leaves them to the enclosing statement instead, which
    // is as long as the `super let` `rustc` uses here keeps them alive.
    quote_spanned! { span =>
        match (&[#(#bytes),*], &[#(#slots),*]) {
            (__rintr_template, __rintr_slots) => unsafe {
                ::core::fmt::Arguments::new::<#template_len, #slots_len>(
                    __rintr_template,
                    __rintr_slots,
                )
            },
        }
    }
}

fn byte_literal(byte: TemplateByte) -> Literal {
    if byte.is_text && byte.value.is_ascii_graphic() && byte.value != b'\'' {
        Literal::byte_character(byte.value)
    } else {
        Literal::u8_suffixed(byte.value)
    }
}
