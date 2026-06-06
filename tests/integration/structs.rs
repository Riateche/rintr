use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
};

#[test]
fn struct_initializer() {
    let output = execute(
        r#"
struct Car {
    speed: u32,
    price: u64,
}
fn main() {
    let car = Car { speed: 1_u32, price: 2_u64 };
    println!("{}", car);
}
    "#,
    )
    .unwrap();
    assert_eq!(output, "Car { speed: 1, price: 2 }\n");
}

#[test]
fn struct_initializer_tuple() {
    let output = execute(
        r#"
struct Car(u32, u64);
fn main() {
    let car = Car(1_u32, 2_u64);
    println!("{}", car);
}
    "#,
    )
    .unwrap();
    assert_eq!(output, "Car(1, 2)\n");
}

#[test]
fn struct_initializer_unit() {
    let output = execute(
        r#"
struct Car;
fn main() {
    let car = Car;
    println!("{}", car);
}
    "#,
    )
    .unwrap();
    assert_eq!(output, "Car\n");
}

#[test]
fn struct_initializer_unknown_field() {
    let error = execute_expecting_error(
        r#"
struct Car {
    speed: u32,
    price: u64,
}
fn main() {
    let car = Car { speed: 1_u32, price: 2_u64, wheels: 5 };
    println!("{}", car);
}
    "#,
    );
    assert_snapshot!(error, @"
    Error: struct `Car` has no field named `wheels`
       ╭─[ main.rs:7:49 ]
       │
     7 │     let car = Car { speed: 1_u32, price: 2_u64, wheels: 5 };
       │                                                 ───┬──
       │                                                    ╰──── no such field
    ───╯
    ");
}

#[test]
fn struct_initializer_missing_field() {
    let error = execute_expecting_error(
        r#"
struct Car {
    speed: u32,
    price: u64,
}
fn main() {
    let car = Car { speed: 1_u32 };
    println!("{}", car);
}
    "#,
    );
    assert_snapshot!(error, @"
    Error: missing field `price` in initializer of `Car`
       ╭─[ main.rs:7:15 ]
       │
     7 │     let car = Car { speed: 1_u32 };
       │               ─┬─
       │                ╰─── missing fields
    ───╯
    ");
}

#[test]
fn struct_initializer_unexpected_number_field() {
    let error = execute_expecting_error(
        r#"
struct Car {
    speed: u32,
    price: u64,
}
fn main() {
    let car = Car { speed: 1_u32, 1: 2_u64 };
    println!("{}", car);
}
    "#,
    );
    assert_snapshot!(error, @"
    Error: expected named fields for struct `Car`, provided number `1`
       ╭─[ main.rs:7:35 ]
       │
     7 │     let car = Car { speed: 1_u32, 1: 2_u64 };
       │                                   ┬
       │                                   ╰── unexpected number field
    ───╯
    ");
}

#[test]
fn struct_initializer_type_mismatch() {
    let error = execute_expecting_error(
        r#"
struct Car {
    speed: u32,
    price: u64,
}
fn main() {
    let car = Car { speed: 1_u32, price: true };
    println!("{}", car);
}
    "#,
    );
    assert_snapshot!(error, @"
    Error: type mismatch: expected u64, provided bool
       ╭─[ main.rs:7:42 ]
       │
     7 │     let car = Car { speed: 1_u32, price: true };
       │                                          ──┬─
       │                                            ╰─── type mismatch
    ───╯
    ");
}
