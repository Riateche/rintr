use crate::runner::execute;

#[test]
#[ignore]
fn generic_fn() {
    assert_eq!(
        execute(
            r#"
            trait IsOdd {
                fn is_odd(self) -> bool;
            }

            impl IsOdd for u32 {
                fn is_odd(self) -> bool {
                    self % 2 == 1
                }
            }

            impl IsOdd for () {
                fn is_odd(self) -> bool {
                    false
                }
            }

            fn oddness<T: IsOdd>(value: T) -> u32 {
                if value.is_odd() {
                    5
                } else {
                    0
                }
            }

            fn main() {
                println!("{}", oddness(1_u32));
                println!("{}", oddness(2_u32));
                println!("{}", oddness(()));
            }
            "#,
        ),
        "5\n0\n0\n"
    );
}
