//! `#[repr(..)]` attribute handling.

use {
    crate::{
        Error, ErrorId,
        error::{ErrorLevel, Result},
        type_::IntegerType,
    },
    serde::{Deserialize, Serialize},
    syn::meta::ParseNestedMeta,
};

/// Same as `rustc`'s cap on `#[repr(align(N))]`.
const MAX_ALIGNMENT: usize = 1 << 29;

/// Which layout algorithm a type asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReprKind {
    #[default]
    Rust,
    C,
    Transparent,
    Simd,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Repr {
    pub kind: ReprKind,
    /// The tag type an `enum` asked for, which also forces a tag onto a single-variant enum.
    pub integer: Option<IntegerType>,
    /// `#[repr(align(N))]`: raises the type's alignment to at least `N`.
    pub align: Option<usize>,
    /// `#[repr(packed)]` is `Some(1)`; `#[repr(packed(N))]` is `Some(N)`.
    pub packed: Option<usize>,
}

/// Which item a `#[repr]` was written on. Every check that rejects a hint depends on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReprItemKind {
    Struct,
    Enum,
    Union,
}

impl ReprItemKind {
    fn description(self) -> &'static str {
        match self {
            ReprItemKind::Struct => "struct",
            ReprItemKind::Enum => "enum",
            ReprItemKind::Union => "union",
        }
    }
}

impl Repr {
    pub fn parse(
        attrs: &[syn::Attribute],
        item: ReprItemKind,
        error_level: ErrorLevel,
    ) -> Result<Self> {
        let mut repr = Self::default();
        for attr in attrs {
            if attr.path().is_ident("repr") {
                attr.parse_nested_meta(|meta| repr.add_hint(meta, item))
                    .map_err(|error| invalid_repr(&error, error_level))?;
            }
        }
        Ok(repr)
    }

    /// Fold one hint from inside a `#[repr(..)]` into `self`.
    ///
    /// A conflict is always reported against the second of the two hints involved, so the
    /// diagnostic lands on a hint whichever order the two were written in -- and whether
    /// they came from one `#[repr]` or two.
    ///
    /// A hint we do not recognize is ignored rather than rejected: `rustc` has more of them
    /// than affect layout here, and turning one away would reject a legal program.
    fn add_hint(&mut self, meta: ParseNestedMeta<'_>, item: ReprItemKind) -> syn::Result<()> {
        if let Some(integer) = integer_hint(&meta) {
            if item != ReprItemKind::Enum {
                return Err(meta.error(format!(
                    "attribute should be applied to an enum, not a {}",
                    item.description()
                )));
            }
            if self.integer.is_some() {
                return Err(meta.error("conflicting representation hints"));
            }
            self.ensure_not_transparent(&meta, item)?;
            self.integer = Some(integer);
        } else if meta.path.is_ident("align") {
            if self.packed.is_some() {
                return Err(meta.error(CONFLICTING_PACKED_AND_ALIGN));
            }
            self.ensure_not_transparent(&meta, item)?;
            let alignment = parse_alignment(&meta, "align")?;
            // `rustc` takes the largest when a type names more than one.
            self.align = Some(self.align.unwrap_or(1).max(alignment));
        } else if meta.path.is_ident("packed") {
            if item == ReprItemKind::Enum {
                return Err(meta.error("attribute should be applied to a struct or union"));
            }
            if self.align.is_some() {
                return Err(meta.error(CONFLICTING_PACKED_AND_ALIGN));
            }
            self.ensure_not_transparent(&meta, item)?;
            self.packed = Some(if has_argument(&meta) {
                parse_alignment(&meta, "packed")?
            } else {
                1
            });
        } else if meta.path.is_ident("Rust") {
            // Names the default, so there is nothing to record.
        } else if let Some(kind) = kind_hint(&meta) {
            if kind == ReprKind::Transparent {
                if self.kind != ReprKind::Rust
                    || self.integer.is_some()
                    || self.align.is_some()
                    || self.packed.is_some()
                {
                    return Err(meta.error(transparent_conflict(item)));
                }
            } else {
                self.ensure_not_transparent(&meta, item)?;
                if self.kind != ReprKind::Rust {
                    return Err(meta.error("conflicting representation hints"));
                }
            }
            self.kind = kind;
        }
        Ok(())
    }

    fn ensure_not_transparent(
        &self,
        meta: &ParseNestedMeta<'_>,
        item: ReprItemKind,
    ) -> syn::Result<()> {
        if self.kind == ReprKind::Transparent {
            return Err(meta.error(transparent_conflict(item)));
        }
        Ok(())
    }
}

const CONFLICTING_PACKED_AND_ALIGN: &str =
    "type has conflicting packed and align representation hints";

fn transparent_conflict(item: ReprItemKind) -> String {
    format!(
        "transparent {} cannot have other repr hints",
        item.description()
    )
}

fn integer_hint(meta: &ParseNestedMeta<'_>) -> Option<IntegerType> {
    let path = &meta.path;
    if path.is_ident("i8") {
        Some(IntegerType::I8)
    } else if path.is_ident("i16") {
        Some(IntegerType::I16)
    } else if path.is_ident("i32") {
        Some(IntegerType::I32)
    } else if path.is_ident("i64") {
        Some(IntegerType::I64)
    } else if path.is_ident("i128") {
        Some(IntegerType::I128)
    } else if path.is_ident("u8") {
        Some(IntegerType::U8)
    } else if path.is_ident("u16") {
        Some(IntegerType::U16)
    } else if path.is_ident("u32") {
        Some(IntegerType::U32)
    } else if path.is_ident("u64") {
        Some(IntegerType::U64)
    } else if path.is_ident("u128") {
        Some(IntegerType::U128)
    } else if path.is_ident("isize") {
        Some(IntegerType::ISize)
    } else if path.is_ident("usize") {
        Some(IntegerType::USize)
    } else {
        None
    }
}

fn kind_hint(meta: &ParseNestedMeta<'_>) -> Option<ReprKind> {
    if meta.path.is_ident("C") {
        Some(ReprKind::C)
    } else if meta.path.is_ident("transparent") {
        Some(ReprKind::Transparent)
    } else if meta.path.is_ident("simd") {
        Some(ReprKind::Simd)
    } else {
        None
    }
}

/// Whether a `(..)` follows the hint's name.
///
/// `meta.input` is the whole remaining list rather than just this hint, so it is not empty
/// merely because this hint has no argument -- a following `, C` would also be in there.
fn has_argument(meta: &ParseNestedMeta<'_>) -> bool {
    meta.input.peek(syn::token::Paren)
}

/// The `N` of `align(N)` or `packed(N)`, consumed from the hint's `(..)`.
fn parse_alignment(meta: &ParseNestedMeta<'_>, name: &str) -> syn::Result<usize> {
    if !has_argument(meta) {
        return Err(meta.error(format!(
            "invalid `repr({name})` attribute: `{name}` needs an argument"
        )));
    }
    let argument;
    syn::parenthesized!(argument in meta.input);
    let literal: syn::LitInt = argument.parse()?;
    let value: usize = literal.base10_parse()?;
    if !value.is_power_of_two() {
        return Err(syn::Error::new(
            literal.span().clone(),
            format!("invalid `repr({name})` attribute: not a power of two"),
        ));
    }
    if value > MAX_ALIGNMENT {
        return Err(syn::Error::new(
            literal.span().clone(),
            format!("invalid `repr({name})` attribute: larger than 2^29"),
        ));
    }
    Ok(value)
}

/// Keeps the `syn` span, which is the whole point of reporting through `syn::Error`.
fn invalid_repr(error: &syn::Error, level: ErrorLevel) -> Error {
    Error::new(
        ErrorId::InvalidRepr,
        &error.span(),
        error,
        "invalid `repr`",
        level,
    )
}
