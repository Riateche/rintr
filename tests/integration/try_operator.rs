use crate::runner::assert_output;

#[test]
fn try_desugared() {
    assert_output(
        r#"
        use core::ops::{Try, ControlFlow, FromResidual};

        fn try_option_some() -> Option<u8> {
            let expr = Some(1u8);
            let value = match expr.branch() {
                ControlFlow::Continue(value) => value,
                ControlFlow::Break(residual) => {
                    return FromResidual::<Option<u8>::Residual>::from_residual(residual)
                }
            };
            Some(value)
        }

        fn try_option_none() -> Option<u8> {
            let expr = None;
            let value = match expr.branch() {
                ControlFlow::Continue(value) => value,
                ControlFlow::Break(residual) => {
                    return FromResidual::<Option<u8>::Residual>::from_residual(residual)
                }
            };
            Some(value)
        }

        fn main() {
            println!("{}", try_option_some());
            println!("{}", try_option_none());
        }
        "#,
        "
        Some(1)
        None
        ",
    );
}

#[test]
fn try_on_option() {
    assert_output(
        r#"
        fn try_option_some() -> Option<u8> {
            let val = Some(1)?;
            Some(val)
        }

        fn try_option_none() -> Option<u8> {
            let val = None?;
            Some(val)
        }

        fn main() {
            println!("{}", try_option_some());
            println!("{}", try_option_none());
        }
        "#,
        "
        Some(1)
        None
        ",
    );
}

#[test]
fn try_on_result() {
    assert_output(
        r#"
        fn try_result_ok() -> Result<u8, u32> {
            let val = Ok::<u8, u32>(1)?;
            Ok(val)
        }

        fn try_result_err() -> Result<u8, u32> {
            let val = Err::<u8, u32>(2)?;
            Ok(val)
        }

        fn main() {
            println!("{}", try_result_ok());
            println!("{}", try_result_err());
        }
        "#,
        "
        Ok(1)
        Err(2)
        ",
    );
}
