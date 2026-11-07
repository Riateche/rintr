use crate::runner::assert_output;

#[test]
fn option_some() {
    assert_output(
        r#"
        fn main() {
            let a = Some(1);
            println_old!("{}", a);
        }
        "#,
        "Some(1)",
    );
}

/// `take` and `replace` go through `mem::replace`, which hands its `&mut` on to
/// `read_via_copy` as a raw pointer and then uses it again.
#[test]
fn option_take_and_replace() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println_old!("{}", self.0);
            }
        }

        fn main() {
            let mut a = Some(1u32);
            let taken = a.take();
            println_old!("{}", a.is_none());
            println_old!("{}", taken.unwrap());
            let old = a.replace(2);
            println_old!("{}", old.is_none());
            println_old!("{}", a.unwrap());
            let mut b = Some(S(3));
            let c = b.take();
            println_old!("{}", b.is_none());
            drop(c);
            println_old!("{}", 0);
        }
        "#,
        "
        true
        1
        true
        2
        true
        3
        0
        ",
    );
}
