use crate::common::{expect_error, expect_output};

mod common;

#[test]
fn if_expression() -> anyhow::Result<()> {
    let output = expect_output(
        r#"
    fn main() {
        let a = true;
        let r = if a {
            1_u32
        } else {
            2_u32
        };
        println!("{}", r);
    }
    "#,
    )?;
    assert_eq!(output, "1\n");

    let output = expect_output(
        r#"
    fn main() {
        let a = false;
        let r = if a {
            1_u32
        } else {
            2_u32
        };
        println!("{}", r);
    }
    "#,
    )?;
    assert_eq!(output, "2\n");

    let error = expect_error(
        r#"
fn main() {
    let a = 2_u32;
    let r = if a {
        1_u32
    } else {
        2_u32
    };
    println!("{}", r);
}
"#,
    )?;
    assert!(
        error.contains("type mismatch: expected bool, provided u32"),
        "actual error: {error}"
    );

    let error = expect_error(
        r#"
fn main() {
    let a = true;
    let r = if a {
        1_u32
    };
    println!("{}", r);
}
"#,
    )?;
    assert!(
        error.contains("type mismatch: expected unit, provided u32"),
        "actual error: {error}"
    );

    let output = expect_output(
        r#"
fn main() {
    let a = false;
    let b = false;
    let r = if a {
        1_u32
    } else if b {
        2_u32
    } else {
        3_u32
    };
    println!("{}", r);
}
"#,
    )?;
    assert_eq!(output, "3\n");
    Ok(())
}
