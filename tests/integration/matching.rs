use crate::runner::assert_output;

#[test]
fn matching_on_enum() {
    assert_output(
        r#"
        enum E {
            A,
            B(u32),
            C { f: u32 },
        }
        fn f(value: E) {
            match value {
                E::A => println!("{}", 1),
                E::B(v) => {
                    println!("{}", 2);
                    println!("{}", v);
                },
                E::C { f } => {
                    println!("{}", 3);
                    println!("{}", f);
                }
            }

        }

        fn main() {
            f(E::A);
            f(E::B(20));
            f(E::C { f: 30 });
        }
        "#,
        "
        1
        2
        20
        3
        30
        ",
    );
}
