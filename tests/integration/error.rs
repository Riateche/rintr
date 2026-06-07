use {
    crate::runner::try_execute,
    insta::assert_snapshot,
    rintr::{ErrorId, suppress_color},
};

#[test]
fn error_debug_display() {
    let error = try_execute(
        r#"
        fn main() {
            let a = true;
            let r = if a {
                1_u32
            };
            println!("{}", r);
        }
        "#,
    )
    .unwrap_err();
    assert!(error.is::<rintr::Error>());
    let error = error.downcast::<rintr::Error>().unwrap();
    let error_text = suppress_color(|| error.to_string());

    assert_snapshot!(error_text, @"
    Error: type mismatch: expected (), provided u32
       ╭─[ main.rs:3:18 ]
       │
     3 │ ╭─▶     let r = if a {
       ┆ ┆
     5 │ ├─▶     };
       │ │
       │ ╰──────────── type mismatch
    ───╯
    ");
    assert_eq!(suppress_color(|| format!("{:?}", error)), error_text);
    assert_eq!(error.id(), ErrorId::TypeMismatch);
}
