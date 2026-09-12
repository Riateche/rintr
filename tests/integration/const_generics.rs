use crate::runner::assert_output;

#[test]
fn struct_const_generics() {
    assert_output(
        r#"
        struct S<const C: usize>(u32);

        impl<const C: usize> S<C> {

            fn report(&self) {
                println!("{}", C);
                println!("{}", self.0);
            }
        }

        fn main() {
            let s = S::<2>(3);
            s.report();
        }
        "#,
        "
        2
        3
        ",
    );
}
