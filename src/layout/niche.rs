//! Niches: the bit patterns a scalar never holds, where an enclosing enum can keep its tag.

use serde::{Deserialize, Serialize};

/// A scalar inside a value whose valid values leave some bit patterns unused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Niche {
    /// Where the scalar starts within the value.
    pub offset: usize,
    /// The scalar's width in bytes.
    pub size: usize,
    pub valid_range: WrappingRange,
}

/// The values a scalar may hold, inclusive at both ends, as the unsigned bits of the
/// scalar -- so `-1i8` is `0xff`. Wraps around when `start > end`: `..0 | 1..` on an `i8`,
/// everything but zero, is `1..=0xff`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WrappingRange {
    pub start: u128,
    pub end: u128,
}

impl Niche {
    /// A niche over the scalar at `offset`, or `None` if `valid_range` leaves nothing over.
    pub fn new(offset: usize, size: usize, valid_range: WrappingRange) -> Option<Self> {
        let niche = Self {
            offset,
            size,
            valid_range,
        };

        if niche.available() > 0 {
            Some(niche)
        } else {
            None
        }
    }

    /// How many bit patterns the scalar never holds.
    pub fn available(&self) -> u128 {
        let WrappingRange { start, end } = self.valid_range;
        start.wrapping_sub(end).wrapping_sub(1) & max_scalar_value(self.size)
    }

    pub(super) fn shifted(self, by: usize) -> Self {
        Self {
            offset: self.offset + by,
            ..self
        }
    }

    /// Claim `count` consecutive invalid values to encode variants with.
    ///
    /// Returns the first value claimed and the niche that is left, whose valid range now
    /// takes in the claimed values. A port of `rustc_abi::Niche::reserve`, so the values
    /// match `rustc`'s -- which is what makes a `transmute` of an `Option` agree with it:
    /// the range grows at whichever end does not have to cross zero.
    pub(super) fn reserve(&self, count: u128) -> Option<(u128, Self)> {
        if count == 0 || count > self.available() {
            return None;
        }
        let max = max_scalar_value(self.size);
        let WrappingRange { start, end } = self.valid_range;
        let with_range = |start, end| Self {
            valid_range: WrappingRange { start, end },
            ..*self
        };
        let move_start = || {
            let start = start.wrapping_sub(count) & max;
            (start, with_range(start, end))
        };
        let move_end = || {
            let niche_start = end.wrapping_add(1) & max;
            (
                niche_start,
                with_range(start, end.wrapping_add(count) & max),
            )
        };
        let reserved = if start > end {
            // Zero is already outside the valid range, so growing the end crosses nothing.
            move_end()
        } else if start <= max - end {
            if count <= start {
                move_start()
            } else {
                move_end()
            }
        } else {
            let moved_end = end.wrapping_add(count) & max;
            if (1..=end).contains(&moved_end) {
                move_start()
            } else {
                move_end()
            }
        };
        Some(reserved)
    }

    /// `value` as the bytes the scalar holds.
    pub(super) fn bytes_of(&self, value: u128) -> Vec<u8> {
        scalar_to_bytes(value, self.size)
    }
}

/// All ones in a scalar `size` bytes wide.
pub(super) fn max_scalar_value(size: usize) -> u128 {
    u128::MAX >> (128 - 8 * size)
}

/// The low `size` bytes of `value`, in the host's byte order like every other value here.
fn scalar_to_bytes(value: u128, size: usize) -> Vec<u8> {
    let bytes = value.to_ne_bytes();
    if cfg!(target_endian = "little") {
        bytes[..size].to_vec()
    } else {
        bytes[bytes.len() - size..].to_vec()
    }
}

/// A scalar's bytes as an integer, sign-extended if `signed`.
pub(super) fn scalar_from_bytes(bytes: &[u8], signed: bool) -> i128 {
    let mut buffer = [0; 16];
    let value = if cfg!(target_endian = "little") {
        buffer[..bytes.len()].copy_from_slice(bytes);
        u128::from_le_bytes(buffer)
    } else {
        buffer[16 - bytes.len()..].copy_from_slice(bytes);
        u128::from_be_bytes(buffer)
    };
    let unused_bits = 128 - 8 * bytes.len() as u32;
    if signed {
        ((value << unused_bits) as i128) >> unused_bits
    } else {
        value as i128
    }
}

/// The niche of a non-null pointer: a word with every value but zero.
pub(super) fn non_null_niche() -> Niche {
    let size = size_of::<usize>();
    Niche {
        offset: 0,
        size,
        valid_range: WrappingRange {
            start: 1,
            end: max_scalar_value(size),
        },
    }
}
