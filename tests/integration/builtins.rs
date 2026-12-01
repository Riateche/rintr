use crate::assert_error;

#[test]
fn transmute_size_mismatch() {
    assert_error!(
        r#"
        fn main() {
            let x: u32 = 1;
            let _y: u64 = unsafe { core::mem::transmute(x) };
        }
        "#,
        rustc: "cannot transmute between types of different sizes, or dependently-sized types",
        @"
    Error: invalid transmute from `u32` (4 bytes) to `u64` (8 bytes)
       ╭─[ main.rs:3:28 ]
       │
     3 │     let _y: u64 = unsafe { core::mem::transmute(x) };
       │                            ───────────┬───────────
       │                                       ╰───────────── size mismatch
    ───╯
    "
    );
}
