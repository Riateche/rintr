use crate::{assert_body, assert_error, runner::assert_output};

#[test]
fn read_static() {
    assert_output(
        r#"
        static A: u32 = 1 + 2;
        static B: (u8, [u16; 2]) = (4, [5, 6]);

        fn main() {
            println!("{}", A);
            println!("{}", B.0);
            println!("{}", B.1[1]);
            let copy = A;
            println!("{}", copy + A);
        }
        "#,
        "
        3
        4
        6
        6
        ",
    );
}

#[test]
fn static_mut_is_shared_between_uses() {
    assert_output(
        r#"
        static mut COUNTER: u32 = 10;

        fn bump() -> u32 {
            unsafe {
                COUNTER += 1;
                COUNTER
            }
        }

        fn main() {
            println!("{}", bump());
            println!("{}", bump());
            unsafe {
                COUNTER = 100;
            }
            println!("{}", bump());
        }
        "#,
        "
        11
        12
        101
        ",
    );
}

#[test]
fn static_mut_fields_and_references() {
    assert_output(
        r#"
        struct Point {
            x: u32,
            y: u32,
        }

        static mut POINT: Point = Point { x: 1, y: 2 };

        fn set(p: &mut u32, value: u32) {
            *p = value;
        }

        fn main() {
            unsafe {
                POINT.x = 5;
                set(&mut *&raw mut POINT.y, 7);
                let r = &mut *&raw mut POINT;
                r.x += 10;
                println!("{}", { POINT.x });
                println!("{}", { POINT.y });
            }
        }
        "#,
        "
        15
        7
        ",
    );
}

#[test]
fn every_use_of_a_static_has_the_same_address() {
    assert_output(
        r#"
        static A: u32 = 7;
        const C: u32 = 7;

        fn static_address() -> usize {
            &A as *const u32 as usize
        }

        fn const_address() -> usize {
            &C as *const u32 as usize
        }

        fn main() {
            println!("{}", static_address() == static_address());
            println!("{}", static_address() == &A as *const u32 as usize);
            println!("{}", static_address() == const_address());
        }
        "#,
        "
        true
        true
        false
        ",
    );
}

#[test]
fn static_refers_to_another_static() {
    assert_output(
        r#"
        static A: u32 = 3;
        static B: &u32 = &A;

        fn main() {
            println!("{}", *B);
            println!("{}", &A as *const u32 == B as *const u32);
        }
        "#,
        "
        3
        true
        ",
    );
}

#[test]
fn static_in_module_and_function() {
    assert_output(
        r#"
        mod m {
            pub static X: u32 = 5;
        }

        use m::X;

        fn main() {
            static mut LOCAL: u32 = 1;
            unsafe {
                LOCAL += X;
                println!("{}", { LOCAL });
            }
            println!("{}", m::X);
        }
        "#,
        "
        6
        5
        ",
    );
}

#[test]
fn zero_sized_static() {
    assert_output(
        r#"
        struct Unit;
        static U: Unit = Unit;
        static E: [u32; 0] = [];

        fn main() {
            let _u = &U;
            println!("{}", E.len());
        }
        "#,
        "
        0
        ",
    );
}

#[test]
fn static_reads_itself() {
    assert_error!(
        r#"
        static A: u32 = A + 1;

        fn main() {
            println!("{}", A);
        }
        "#,
        rustc: "encountered static that tried to access itself during initialization",
        @"
    Error: cannot evaluate static `crate::A` because its initializer reads it
       ╭─[ main.rs:1:8 ]
       │
     1 │ static A: u32 = A + 1;
       │        ┬
       │        ╰── cyclic definition
    ───╯
    "
    );
}

#[test]
fn static_in_pattern() {
    assert_error!(
        r#"
        static A: u32 = 1;

        fn main() {
            match 1u32 {
                A => {}
            }
        }
        "#,
        rustc: "match bindings cannot shadow statics",
        @"
    Error: match bindings cannot shadow statics, found static `A`
       ╭─[ main.rs:5:9 ]
       │
     5 │         A => {}
       │         ┬
       │         ╰── cannot be named the same as a static
    ───╯
    "
    );
}

#[test]
fn static_is_a_place() {
    assert_body!(
        r#"
        static mut A: u32 = 1;

        fn f() -> u32 {
            unsafe {
                A = 2;
                A
            }
        }

        fn main() {}
        "#,
        "f",
        @"
    fn f() -> u32 {
        let _return: u32;
        let _low1: u32;
        let _low2: *mut u32;
        let _low3: *mut u32;

        {
            _low1 = 2;
            _low2 = &raw A;
            (*_low2) = _low1;
            drop _low2, _low1;
        }
        {
            _low3 = &raw A;
            _return = (*_low3);
            drop _low3;
        }
    }
    "
    );
}
