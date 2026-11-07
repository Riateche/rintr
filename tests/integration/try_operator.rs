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
            println_old!("{}", try_option_some());
            println_old!("{}", try_option_none());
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
            println_old!("{}", try_option_some());
            println_old!("{}", try_option_none());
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
            println_old!("{}", try_result_ok());
            println_old!("{}", try_result_err());
        }
        "#,
        "
        Ok(1)
        Err(2)
        ",
    );
}

#[test]
fn try_on_inferred_local() {
    assert_output(
        r#"
        fn inner(ok: bool) -> Result<u8, u32> {
            if ok { Ok(1) } else { Err(2) }
        }

        fn outer(ok: bool) -> Result<u8, u32> {
            let result = inner(ok);
            let val = result?;
            Ok(val)
        }

        fn main() {
            println_old!("{}", outer(true));
            println_old!("{}", outer(false));
        }
        "#,
        "
        Ok(1)
        Err(2)
        ",
    );
}

#[test]
fn try_on_inferred_local_converting_error() {
    assert_output(
        r#"
        struct Wrap(u32);

        impl From<u32> for Wrap {
            fn from(code: u32) -> Wrap {
                Wrap(code)
            }
        }

        fn inner(ok: bool) -> Result<u8, u32> {
            if ok { Ok(1) } else { Err(2) }
        }

        fn outer(ok: bool) -> Result<u8, Wrap> {
            let result = inner(ok);
            let val = result?;
            Ok(val)
        }

        fn main() {
            println_old!("{}", outer(true).is_ok());
            println_old!("{}", outer(false).is_ok());
        }
        "#,
        "
        true
        false
        ",
    );
}

#[test]
fn match_with_only_diverging_arms() {
    assert_output(
        r#"
        fn pick(c: bool) -> u64 {
            let value = match c {
                true => return 7,
                false => return 9,
            };
            value
        }

        fn main() {
            println_old!("{}", pick(true));
            println_old!("{}", pick(false));
        }
        "#,
        "
        7
        9
        ",
    );
}

/// The two arms a `?` desugars into are scoped where every other arm is, so generated and
/// source-written arms coexist in one body without colliding.
#[test]
fn try_alongside_written_match() {
    assert_output(
        r#"
        fn classify(v: Option<u8>) -> Option<u8> {
            let a = v?;
            let b = match a {
                0 => 100,
                n => n,
            };
            let c = Some(b)?;
            Some(c)
        }

        fn main() {
            println_old!("{}", classify(Some(3)));
            println_old!("{}", classify(Some(0)));
            println_old!("{}", classify(None));
        }
        "#,
        "
        Some(3)
        Some(100)
        None
        ",
    );
}
