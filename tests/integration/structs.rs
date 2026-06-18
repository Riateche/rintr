use {
    crate::runner::{execute, execute_expecting_error},
    insta::assert_snapshot,
};

#[test]
fn struct_initializer() {
    assert_eq!(
        execute(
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
        ),
        "Car { speed: 1, price: 2 }\n"
    );
}

#[test]
fn struct_initializer_tuple() {
    assert_eq!(
        execute(
            r#"
            struct Car(u32, u64);
            fn main() {
                let car = Car(1_u32, 2_u64);
                println!("{}", car);
            }
            "#,
        ),
        "Car(1, 2)\n"
    );
}

#[test]
fn struct_initializer_unit() {
    assert_eq!(
        execute(
            r#"
            struct Car;
            fn main() {
                let car = Car;
                println!("{}", car);
            }
            "#,
        ),
        "Car\n"
    );
}

#[test]
fn struct_initializer_unknown_field() {
    assert_snapshot!(execute_expecting_error(
    r#"
    struct Car {
        speed: u32,
        price: u64,
    }
    fn main() {
        let car = Car { speed: 1_u32, price: 2_u64, wheels: 5 };
        println!("{}", car);
    }
    "#),

    @"
    Error: struct `Car` has no field named `wheels`
       ╭─[ main.rs:6:49 ]
       │
     6 │     let car = Car { speed: 1_u32, price: 2_u64, wheels: 5 };
       │                                                 ───┬──
       │                                                    ╰──── no such field
    ───╯
    ");
}

#[test]
fn struct_initializer_missing_field() {
    assert_snapshot!(execute_expecting_error(
    r#"
    struct Car {
        speed: u32,
        price: u64,
    }
    fn main() {
        let car = Car { speed: 1_u32 };
        println!("{}", car);
    }
    "#),

    @"
    Error: missing field `price` in initializer of struct `Car`
       ╭─[ main.rs:6:15 ]
       │
     6 │     let car = Car { speed: 1_u32 };
       │               ─┬─
       │                ╰─── missing fields
    ───╯
    ");
}

#[test]
fn struct_initializer_unexpected_number_field() {
    assert_snapshot!(execute_expecting_error(
    r#"
    struct Car {
        speed: u32,
        price: u64,
    }
    fn main() {
        let car = Car { speed: 1_u32, 1: 2_u64 };
        println!("{}", car);
    }
    "#),

    @"
    Error: expected named fields for struct `Car`, provided number `1`
       ╭─[ main.rs:6:35 ]
       │
     6 │     let car = Car { speed: 1_u32, 1: 2_u64 };
       │                                   ┬
       │                                   ╰── unexpected number field
    ───╯
    ");
}

#[test]
fn struct_initializer_type_mismatch() {
    assert_snapshot!(execute_expecting_error(
    r#"
    struct Car {
        speed: u32,
        price: u64,
    }
    fn main() {
        let car = Car { speed: 1_u32, price: true };
        println!("{}", car);
    }
    "#),

    @"
    Error: type mismatch: expected u64, provided bool
       ╭─[ main.rs:6:42 ]
       │
     6 │     let car = Car { speed: 1_u32, price: true };
       │                                          ──┬─
       │                                            ╰─── type mismatch
    ───╯
    ");
}

#[test]
fn struct_in_struct() {
    assert_eq!(
        execute(
            r#"
            struct Engine {
                horses: usize,
            }
            struct Car {
                speed: u32,
                price: u64,
                engine: Engine,
            }

            fn main() {
                let car = Car { speed: 1, price: 2, engine: Engine { horses: 3 } };
                println!("{}", car);
            }
            "#,
        ),
        "Car { speed: 1, price: 2, engine: Engine { horses: 3 } }\n"
    );
}

#[test]
#[ignore]
fn struct_in_struct_reversed() {
    assert_eq!(
        execute(
            r#"
            struct Car {
                speed: u32,
                price: u64,
                engine: Engine,
            }
            struct Engine {
                horses: usize,
            }

            fn main() {
                let car = Car { speed: 1, price: 2, engine: Engine { horses: 3 } };
                println!("{}", car);
            }
            "#,
        ),
        "Car { speed: 1, price: 2, engine: Engine { horses: 3 } }\n"
    );
}

#[test]
#[ignore]
fn struct_in_struct_module() {
    assert_eq!(
        execute(
            r#"
            use mod1::Engine;

            struct Car {
                speed: u32,
                price: u64,
                engine: Engine,
            }

            mod mod1 {
                pub struct Engine {
                    pub horses: usize,
                }
            }

            fn main() {
                let car = Car { speed: 1, price: 2, engine: Engine { horses: 3 } };
                println!("{}", car);
            }
            "#,
        ),
        "Car { speed: 1, price: 2, engine: Engine { horses: 3 } }\n"
    );
}
