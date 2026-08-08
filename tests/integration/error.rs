use {
    crate::runner::try_execute,
    insta::assert_snapshot,
    rintr::{ErrorId, ThreadLocalConfig, with_thread_local_config},
};

pub fn with_thread_local_config_for_test<R>(f: impl FnOnce() -> R) -> R {
    with_thread_local_config(
        ThreadLocalConfig {
            suppress_color: true,
            suppress_backtrace: true,
        },
        f,
    )
}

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
    let error_text = with_thread_local_config_for_test(|| error.to_string());

    assert_snapshot!(error_text, @"
    Error: type mismatch: expected `()`, provided `u32`
       ╭─[ main.rs:4:9 ]
       │
     4 │         1_u32
       │         ──┬──
       │           ╰──── type mismatch
    ───╯
    ");
    assert_eq!(
        with_thread_local_config_for_test(|| format!("{:?}", error)),
        error_text
    );
    assert_eq!(error.id(), ErrorId::TypeMismatch);
}
