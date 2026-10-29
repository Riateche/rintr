use {
    super::*,
    std::{fmt, mem, slice},
};

/// The template this module would build for an invocation, or `None` where the
/// literal-only representation is used instead.
fn template(invocation: &str) -> Option<Vec<u8>> {
    let macro_: syn::Macro = syn::parse_str(invocation).expect("invocation does not parse");
    let (literal, arguments) = parse_input(&macro_).expect("input does not parse");
    let format_args =
        parse_format_string(&literal, arguments).expect("format string does not parse");
    match format_args.pieces.as_slice() {
        [] | [Piece::Literal(_)] => None,
        _ => Some(encode(&format_args).iter().map(|byte| byte.value).collect()),
    }
}

/// The template `rustc` built, read out of a real `fmt::Arguments`.
fn rustc_template(arguments: fmt::Arguments<'_>) -> Option<Vec<u8>> {
    // (UN)SAFETY: fields of `fmt::Arguments` are private, so transmuting is the only way in.
    // **This is definitely undefined behavior and may break in the future**,
    // but it's okay because we only use it in tests.
    let [template, args]: [usize; 2] = unsafe { mem::transmute(arguments) };
    // A tagged `args` is the literal-only representation, which has no template.
    if args & 1 == 1 {
        return None;
    }
    let start = template as *const u8;
    let mut pos = start;
    // The same walk `core::fmt::write` does, to find where the template ends: a zero
    // byte terminates it, but zero bytes also occur inside pieces and fields.
    unsafe {
        loop {
            let byte = *pos;
            pos = pos.add(1);
            if byte == TEMPLATE_END {
                break;
            } else if byte < LONG_LITERAL {
                pos = pos.add(usize::from(byte));
            } else if byte == LONG_LITERAL {
                let len = u16::from_le_bytes([*pos, *pos.add(1)]);
                pos = pos.add(2 + usize::from(len));
            } else {
                let fields = [HAS_FLAGS, HAS_WIDTH, HAS_PRECISION, HAS_ARG_INDEX];
                let widths = [4, 2, 2, 2];
                let skip: usize = fields
                    .iter()
                    .zip(widths)
                    .filter(|(field, _)| byte & **field != 0)
                    .map(|(_, width)| width)
                    .sum();
                pos = pos.add(skip);
            }
        }
        let len = pos.offset_from(start).unsigned_abs();
        Some(slice::from_raw_parts(start, len).to_vec())
    }
}

/// Assert that we encode an invocation exactly as `rustc` does.
macro_rules! assert_same_as_rustc {
    ($($arguments:tt)*) => {{
        let invocation = format!("format_args!({})", stringify!($($arguments)*));
        assert_eq!(
            template(&invocation).as_deref(),
            rustc_template(format_args!($($arguments)*)).as_deref(),
            "{invocation}",
        );
    }};
}

/// Placeholders that take their arguments in order, which is almost all of them.
#[test]
fn matches_rustc_for_plain_placeholders() {
    let x: u32 = 1;
    let y: u32 = 2;
    let name: u32 = 7;
    assert_same_as_rustc!("abc{}def", x);
    assert_same_as_rustc!("{}", x);
    assert_same_as_rustc!("{}{}", x, y);
    assert_same_as_rustc!("{0}", x);
    assert_same_as_rustc!("{}{}{}{}", x, y, x, y);
    assert_same_as_rustc!("hello {name}\n");
    assert_same_as_rustc!("{n}", n = x);
    assert_same_as_rustc!("{{{}}}", x);
    assert_same_as_rustc!("{:?}{}", x, y);
}

/// The literal-only representation, which has no template at all. Braces are unescaped
/// on the way in, so `{{}}` is the two-character string `{}`.
#[test]
fn matches_rustc_for_literals() {
    assert_same_as_rustc!("abc");
    assert_same_as_rustc!("");
    assert_same_as_rustc!("{{}}");
    assert_same_as_rustc!("a{{b}}c");
}

/// One formatting function per trait, and `x?`/`X?` as `Debug` plus a flag.
#[test]
fn matches_rustc_for_formatting_traits() {
    let x: u32 = 1;
    assert_same_as_rustc!("{:?}", x);
    assert_same_as_rustc!("{:x?}", x);
    assert_same_as_rustc!("{:X?}", x);
    assert_same_as_rustc!("{:#?}", x);
    assert_same_as_rustc!("{:o}", x);
    assert_same_as_rustc!("{:x}", x);
    assert_same_as_rustc!("{:X}", x);
    assert_same_as_rustc!("{:b}", x);
    assert_same_as_rustc!("{:e}", x);
    assert_same_as_rustc!("{:E}", x);
    assert_same_as_rustc!("{:p}", &x);
}

#[test]
fn matches_rustc_for_flags_and_counts() {
    let x: u32 = 1;
    let w: usize = 5;
    assert_same_as_rustc!("{:<}", x);
    assert_same_as_rustc!("{:0}", x);
    assert_same_as_rustc!("{:5}", x);
    assert_same_as_rustc!("{:>8}", x);
    assert_same_as_rustc!("{:<8}", x);
    assert_same_as_rustc!("{:^8}", x);
    assert_same_as_rustc!("{:-<5}", x);
    assert_same_as_rustc!("{:*^9}", x);
    assert_same_as_rustc!("{: >4}", x);
    // A fill outside ASCII, to pin the 21-bit fill field.
    assert_same_as_rustc!("{:\u{1F600}>4}", x);
    assert_same_as_rustc!("{:+}", x);
    assert_same_as_rustc!("{:#x}", x);
    assert_same_as_rustc!("{:04X}", x);
    assert_same_as_rustc!("{:#034x}", x);
    assert_same_as_rustc!("{:.3}", x);
    assert_same_as_rustc!("{:8.3}", x);
    assert_same_as_rustc!("{:^+#.3}", x);
    assert_same_as_rustc!("{:0$}", w);
    assert_same_as_rustc!("{:00}", x);
    assert_same_as_rustc!("{:.0$}", w);
    assert_same_as_rustc!("{:1$}", x, w);
    assert_same_as_rustc!("{0:01$x}", x, w);
    assert_same_as_rustc!("{:.1$}", x, w);
    assert_same_as_rustc!("{:1$.2$}", x, w, w);
    assert_same_as_rustc!("{:-<5.1$}", x, w);
}

/// An argument two placeholders ask for. Where they ask for the same formatting function
/// it is one slot reached twice; where they ask for different ones it is two slots, and
/// the argument is written into the expansion once per slot.
#[test]
fn matches_rustc_for_shared_arguments() {
    let x: u32 = 1;
    let y: u32 = 2;
    assert_same_as_rustc!("{0} {0}", x);
    assert_same_as_rustc!("{}{0}", x);
    assert_same_as_rustc!("{0} {0:?}", x);
    assert_same_as_rustc!("{0:?} {0}", x);
    assert_same_as_rustc!("{0:?} {0:x?}", x);
    assert_same_as_rustc!("{0:x} {0:X}", x);
    assert_same_as_rustc!("{0:5} {0:6}", x);
    assert_same_as_rustc!("{0} {1} {0}", x, y);
}

/// Where the slot order deliberately differs from `rustc`'s: see the module comment.
/// Both encodings say the same thing, ours by writing the index down.
#[test]
fn placeholders_out_of_order_name_their_slot() {
    // `rustc` reorders the slots to `[y, x]` and needs no index; we keep them in source
    // order and point at them.
    assert_eq!(
        template("format_args!(\"{1} {0}\", x, y)"),
        Some(vec![
            PLACEHOLDER | HAS_ARG_INDEX,
            1,
            0,
            1,
            b' ',
            // Slot 1 was just taken, so even slot 0 has to name itself now.
            PLACEHOLDER | HAS_ARG_INDEX,
            0,
            0,
            TEMPLATE_END,
        ]),
    );
    // `{:.*}` reads the precision from the argument before the value, so even a single
    // placeholder can reach backwards. The precision's own field is gone because its
    // slot is 0, which is what the decoder would have assumed.
    assert_eq!(
        template("format_args!(\"{:.*}\", w, x)"),
        Some(vec![
            PLACEHOLDER | HAS_FLAGS | HAS_ARG_INDEX | PRECISION_IS_SLOT,
            0x20,
            0x00,
            0x00,
            0x70,
            1,
            0,
            TEMPLATE_END,
        ]),
    );
}

/// The two literal-piece forms, and the boundary between them.
#[test]
fn literal_pieces_switch_form_at_128_bytes() {
    let short = "a".repeat(MAX_SHORT_LITERAL);
    let long = "a".repeat(MAX_SHORT_LITERAL + 1);
    assert_eq!(
        template(&format!("format_args!(\"{short}{{}}\", x)")),
        Some(
            [MAX_SHORT_LITERAL as u8]
                .into_iter()
                .chain(short.bytes())
                .chain([PLACEHOLDER, TEMPLATE_END])
                .collect()
        ),
    );
    assert_eq!(
        template(&format!("format_args!(\"{long}{{}}\", x)")),
        Some(
            [LONG_LITERAL, 0x80, 0x00]
                .into_iter()
                .chain(long.bytes())
                .chain([PLACEHOLDER, TEMPLATE_END])
                .collect()
        ),
    );
}

/// A piece longer than its `u16` length splits, and splits between characters.
#[test]
fn literal_pieces_longer_than_u16_are_split() {
    // The last character straddles the boundary, so the first piece is one byte short of
    // the maximum and the character goes in the second.
    let text = format!("{}\u{1F600}{}", "a".repeat(MAX_LITERAL - 2), "b".repeat(8));
    let mut encoded = Vec::new();
    encode_literal(&text, &mut encoded);
    let out: Vec<u8> = encoded.iter().map(|byte| byte.value).collect();
    assert_eq!(out[0], LONG_LITERAL);
    let first = usize::from(u16::from_le_bytes([out[1], out[2]]));
    assert_eq!(first, MAX_LITERAL - 2);
    let rest = &out[3 + first..];
    assert_eq!(rest[0], 12);
    assert_eq!(&rest[1..], "\u{1F600}bbbbbbbb".as_bytes());
}
