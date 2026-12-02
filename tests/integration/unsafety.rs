//! Tests for the unsafety check: unsafe operations are rejected outside of an unsafe
//! context, and accepted inside one.

use crate::{assert_error, runner::assert_output};

#[test]
fn unsafe_fn_call() {
    assert_error!(
        r#"
        unsafe fn danger() {}

        fn main() {
            danger();
        }
        "#,
        @"
    Error: call to unsafe function `danger` is unsafe and requires unsafe block
       ╭─[ main.rs:4:5 ]
       │
     4 │     danger();
       │     ────┬───
       │         ╰───── call to unsafe function
    ───╯
    "
    );
}

#[test]
fn unsafe_method_call() {
    assert_error!(
        r#"
        struct S;

        impl S {
            unsafe fn danger(&self) {}
        }

        fn main() {
            S.danger();
        }
        "#,
        @"
    Error: call to unsafe function `S::danger` is unsafe and requires unsafe block
       ╭─[ main.rs:8:5 ]
       │
     8 │     S.danger();
       │     ─────┬────
       │          ╰────── call to unsafe function
    ───╯
    "
    );
}

#[test]
fn unsafe_associated_fn_call() {
    assert_error!(
        r#"
        struct S;

        impl S {
            unsafe fn danger() {}
        }

        fn main() {
            S::danger();
        }
        "#,
        @"
    Error: call to unsafe function `S::danger` is unsafe and requires unsafe block
       ╭─[ main.rs:8:5 ]
       │
     8 │     S::danger();
       │     ─────┬─────
       │          ╰─────── call to unsafe function
    ───╯
    "
    );
}

#[test]
fn unsafe_trait_method_call() {
    assert_error!(
        r#"
        trait Tr {
            unsafe fn danger(&self);
        }

        struct S;

        impl Tr for S {
            unsafe fn danger(&self) {}
        }

        fn main() {
            S.danger();
        }
        "#,
        @"
    Error: call to unsafe function `Tr::danger` is unsafe and requires unsafe block
        ╭─[ main.rs:12:5 ]
        │
     12 │     S.danger();
        │     ─────┬────
        │          ╰────── call to unsafe function
    ────╯
    "
    );
}

#[test]
fn unsafe_fn_in_module_call() {
    assert_error!(
        r#"
        mod m {
            pub unsafe fn danger() {}
        }

        fn main() {
            m::danger();
        }
        "#,
        @"
    Error: call to unsafe function `danger` is unsafe and requires unsafe block
       ╭─[ main.rs:6:5 ]
       │
     6 │     m::danger();
       │     ─────┬─────
       │          ╰─────── call to unsafe function
    ───╯
    "
    );
}

#[test]
fn unsafe_core_fn_call() {
    assert_error!(
        r#"
        fn main() {
            let x: f32 = core::mem::transmute(1u32);
            println!("{x}");
        }
        "#,
        rustc: "is unsafe and requires unsafe block",
        @"
    Error: call to unsafe function `transmute` is unsafe and requires unsafe block
       ╭─[ main.rs:2:18 ]
       │
     2 │     let x: f32 = core::mem::transmute(1u32);
       │                  ─────────────┬────────────
       │                               ╰────────────── call to unsafe function
    ───╯
    "
    );
}

#[test]
fn extern_fn_call() {
    assert_error!(
        r#"
        unsafe extern "C" {
            fn abs(x: i32) -> i32;
        }

        fn main() {
            abs(-1);
        }
        "#,
        @"
    Error: call to unsafe function `abs` is unsafe and requires unsafe block
       ╭─[ main.rs:6:5 ]
       │
     6 │     abs(-1);
       │     ───┬───
       │        ╰───── call to unsafe function
    ───╯
    "
    );
}

#[test]
fn unsafe_fn_pointer_call() {
    assert_error!(
        r#"
        unsafe fn danger() {}

        fn main() {
            let f: unsafe fn() = danger;
            f();
        }
        "#,
        @"
    Error: call to unsafe function is unsafe and requires unsafe block
       ╭─[ main.rs:5:5 ]
       │
     5 │     f();
       │     ─┬─
       │      ╰─── call to unsafe function
    ───╯
    "
    );
}

#[test]
fn raw_pointer_read() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let p = &raw const x;
            let y = *p;
            println!("{y}");
        }
        "#,
        @"
    Error: dereference of raw pointer is unsafe and requires unsafe block
       ╭─[ main.rs:4:13 ]
       │
     4 │     let y = *p;
       │             ─┬
       │              ╰── dereference of raw pointer
    ───╯
    "
    );
}

#[test]
fn raw_pointer_write() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let p = &raw mut x;
            *p = 2;
            println!("{x}");
        }
        "#,
        @"
    Error: dereference of raw pointer is unsafe and requires unsafe block
       ╭─[ main.rs:4:5 ]
       │
     4 │     *p = 2;
       │     ─┬
       │      ╰── dereference of raw pointer
    ───╯
    "
    );
}

#[test]
fn raw_pointer_field() {
    assert_error!(
        r#"
        struct S {
            a: u8,
        }

        fn main() {
            let s = S { a: 1 };
            let p = &raw const s;
            let a = (*p).a;
            println!("{a}");
        }
        "#,
        @"
    Error: dereference of raw pointer is unsafe and requires unsafe block
       ╭─[ main.rs:8:14 ]
       │
     8 │     let a = (*p).a;
       │              ─┬
       │               ╰── dereference of raw pointer
    ───╯
    "
    );
}

#[test]
fn raw_pointer_field_address() {
    assert_error!(
        r#"
        struct S {
            a: u8,
        }

        fn main() {
            let s = S { a: 1 };
            let p = &raw const s;
            let a = &raw const (*p).a;
            println!("{}", a.is_null());
        }
        "#,
        @"
    Error: dereference of raw pointer is unsafe and requires unsafe block
       ╭─[ main.rs:8:25 ]
       │
     8 │     let a = &raw const (*p).a;
       │                         ─┬
       │                          ╰── dereference of raw pointer
    ───╯
    "
    );
}

#[test]
fn static_mut_read() {
    assert_error!(
        r#"
        static mut COUNTER: u32 = 0;

        fn main() {
            let x = COUNTER;
            println!("{x}");
        }
        "#,
        @"
    Error: use of mutable static is unsafe and requires unsafe block
       ╭─[ main.rs:4:13 ]
       │
     4 │     let x = COUNTER;
       │             ───┬───
       │                ╰───── use of mutable static
    ───╯
    "
    );
}

#[test]
fn static_mut_write() {
    assert_error!(
        r#"
        static mut COUNTER: u32 = 0;

        fn main() {
            COUNTER = 1;
        }
        "#,
        @"
    Error: use of mutable static is unsafe and requires unsafe block
       ╭─[ main.rs:4:5 ]
       │
     4 │     COUNTER = 1;
       │     ───┬───
       │        ╰───── use of mutable static
    ───╯
    "
    );
}

#[test]
fn union_field_read() {
    assert_error!(
        r#"
        union U {
            a: u32,
            b: f32,
        }

        fn main() {
            let u = U { a: 1 };
            let b = u.b;
            println!("{b}");
        }
        "#,
        @"
    Error: access to union field is unsafe and requires unsafe block
       ╭─[ main.rs:8:13 ]
       │
     8 │     let b = u.b;
       │             ─┬─
       │              ╰─── access to union field
    ───╯
    "
    );
}

#[test]
fn union_field_compound_assignment() {
    assert_error!(
        r#"
        union U {
            a: u32,
            b: f32,
        }

        fn main() {
            let mut u = U { a: 1 };
            u.a += 1;
        }
        "#,
        @"
    Error: access to union field is unsafe and requires unsafe block
       ╭─[ main.rs:8:5 ]
       │
     8 │     u.a += 1;
       │     ─┬─
       │      ╰─── access to union field
    ───╯
    "
    );
}

#[test]
fn union_field_write_through_pointer_field() {
    assert_error!(
        r#"
        union U {
            a: u32,
            p: *mut u32,
        }

        fn main() {
            let mut x = 0;
            let u = U { p: &raw mut x };
            unsafe {
                *u.p = 1;
            }
            let p = u.p;
            println!("{}", p.is_null());
        }
        "#,
        @"
    Error: access to union field is unsafe and requires unsafe block
        ╭─[ main.rs:12:13 ]
        │
     12 │     let p = u.p;
        │             ─┬─
        │              ╰─── access to union field
    ────╯
    "
    );
}

#[test]
fn union_pattern_binding() {
    assert_error!(
        r#"
        union U {
            a: u32,
            b: f32,
        }

        fn main() {
            let u = U { a: 1 };
            let U { a } = u;
            println!("{a}");
        }
        "#,
        @"
    Error: access to union field is unsafe and requires unsafe block
       ╭─[ main.rs:8:13 ]
       │
     8 │     let U { a } = u;
       │             ┬
       │             ╰── access to union field
    ───╯
    "
    );
}

#[test]
fn union_pattern_literal() {
    assert_error!(
        r#"
        union U {
            a: u32,
            b: f32,
        }

        fn main() {
            let u = U { a: 1 };
            match u {
                U { a: 1 } => println!("one"),
                U { b: _ } => println!("other"),
            }
        }
        "#,
        @r#"
    Error: access to union field is unsafe and requires unsafe block
       ╭─[ main.rs:9:16 ]
       │
     9 │         U { a: 1 } => println!("one"),
       │                ┬
       │                ╰── access to union field
    ───╯
    "#
    );
}

#[test]
fn unsafe_call_in_closure() {
    assert_error!(
        r#"
        unsafe fn danger() {}

        fn main() {
            let c = || danger();
            c();
        }
        "#,
        @"
    Error: call to unsafe function `danger` is unsafe and requires unsafe block
       ╭─[ main.rs:4:16 ]
       │
     4 │     let c = || danger();
       │                ────┬───
       │                    ╰───── call to unsafe function
    ───╯
    "
    );
}

#[test]
fn unsafe_block_does_not_cover_nested_fn() {
    assert_error!(
        r#"
        unsafe fn danger() {}

        fn main() {
            unsafe {
                fn inner() {
                    danger();
                }
                inner();
                danger();
            }
        }
        "#,
        @"
    Error: call to unsafe function `danger` is unsafe and requires unsafe block
       ╭─[ main.rs:6:13 ]
       │
     6 │             danger();
       │             ────┬───
       │                 ╰───── call to unsafe function
    ───╯
    "
    );
}

#[test]
fn several_unsafe_operations() {
    assert_error!(
        r#"
        unsafe fn danger() {}

        fn main() {
            let x = 1;
            let p = &raw const x;
            danger();
            let y = *p;
            println!("{y}");
        }
        "#,
        rustc: [
            "call to unsafe function `danger` is unsafe and requires unsafe block",
            "dereference of raw pointer is unsafe and requires unsafe block",
        ],
        @"
    Error: 2 errors encountered
       ╭─[ main.rs:3:4 ]
       │
     3 │ fn main() {
       │    ──┬─
       │      ╰─── multiple errors
       │
     6 │     danger();
       │     ────┬───
       │         ╰───── call to unsafe function `danger` is unsafe and requires unsafe block
     7 │     let y = *p;
       │             ─┬
       │              ╰── dereference of raw pointer is unsafe and requires unsafe block
    ───╯
    "
    );
}

#[test]
fn unsafe_fn_is_not_a_safe_fn_pointer() {
    assert_error!(
        r#"
        unsafe fn danger() {}

        fn main() {
            let f: fn() = danger;
            f();
        }
        "#,
        rustc: "mismatched types",
        @"
    Error: type mismatch: expected `fn()`, provided `unsafe fn()`
       ╭─[ main.rs:4:19 ]
       │
     4 │     let f: fn() = danger;
       │            ──┬─   ───┬──
       │              │       ╰──── type mismatch
       │              │
       │              ╰──────────── expected due to this
    ───╯
    "
    );
}

#[test]
fn unsafe_fn_does_not_implement_fn() {
    assert_error!(
        r#"
        unsafe fn danger() {}

        fn call(f: impl Fn()) {
            f();
        }

        fn main() {
            call(danger);
        }
        "#,
        rustc: "expected a `Fn()` closure",
        @"
    Error: 2 errors encountered
       ╭─[ main.rs:7:4 ]
       │
     7 │ fn main() {
       │    ──┬─
       │      ╰─── multiple errors
     8 │     call(danger);
       │     ──┬─
       │       ╰─── the trait bound `unsafe fn(): core::ops::function::Fn<()>` is not satisfied
       │
       ├─[ main.rs:7:4 ]
       │
     3 │ fn call(f: impl Fn()) {
       │                 ──┬─
       │                   ╰─── required by this bound in function `call`
       │
     8 │     call(danger);
       │     ──┬─
       │       ╰─── the trait bound `unsafe fn(): core::ops::function::FnOnce<()>` is not satisfied
       │
       ├─[ main.rs:7:4 ]
       │
     3 │ fn call(f: impl Fn()) {
       │                 ─┬
       │                  ╰── required by this bound in function `call`
    ───╯
    "
    );
}

#[test]
fn unsafe_fn_cast_to_safe_fn_pointer() {
    assert_error!(
        r#"
        unsafe fn danger() {}

        fn main() {
            let f = danger as fn();
            f();
        }
        "#,
        rustc: "non-primitive cast",
        @"
    Error: unable to cast from type `unsafe fn()` to type `fn()`
       ╭─[ main.rs:4:20 ]
       │
     4 │     let f = danger as fn();
       │                    ─┬
       │                     ╰── an `unsafe fn` cannot be cast to a safe function pointer
    ───╯
    "
    );
}

#[test]
fn unsafe_impl_of_safe_trait() {
    assert_error!(
        r#"
        trait Tr {}

        struct S;

        unsafe impl Tr for S {}

        fn main() {}
        "#,
        @"
    Error: implementing the trait `Tr` is not unsafe
       ╭─[ main.rs:5:1 ]
       │
     5 │ unsafe impl Tr for S {}
       │ ───┬──
       │    ╰──── `unsafe` is not allowed on an impl of a safe trait
    ───╯
    "
    );
}

#[test]
fn safe_impl_of_unsafe_trait() {
    assert_error!(
        r#"
        unsafe trait Tr {}

        struct S;

        impl Tr for S {}

        fn main() {}
        "#,
        @"
    Error: the trait `Tr` requires an `unsafe impl` declaration
       ╭─[ main.rs:5:1 ]
       │
     5 │ impl Tr for S {}
       │ ──┬─
       │   ╰─── this impl of an unsafe trait is not declared `unsafe`
    ───╯
    "
    );
}

#[test]
fn unsafe_inherent_impl() {
    assert_error!(
        r#"
        struct S;

        unsafe impl S {}

        fn main() {}
        "#,
        @"
    Error: inherent impls cannot be unsafe
       ╭─[ main.rs:3:1 ]
       │
     3 │ unsafe impl S {}
       │ ───┬──
       │    ╰──── `unsafe` is not allowed on an inherent impl
    ───╯
    "
    );
}

#[test]
fn layout_constrained_type_initialization() {
    assert_error!(
        r#"
        #![feature(rustc_attrs)]

        #[rustc_layout_scalar_valid_range_start(1)]
        struct NonZero(u32);

        fn main() {
            let x = NonZero(1);
            println!("{}", unsafe { x.0 });
        }
        "#,
        // The toolchain the tests are checked with no longer has the attribute that the
        // bundled `core` uses, so what it rejects is the attribute.
        rustc: "cannot find attribute `rustc_layout_scalar_valid_range_start` in this scope",
        @"
    Error: initializing type with `rustc_layout_scalar_valid_range` attr is unsafe and requires unsafe block
       ╭─[ main.rs:7:13 ]
       │
     7 │     let x = NonZero(1);
       │             ─────┬────
       │                  ╰────── initializing type with `rustc_layout_scalar_valid_range` attr
    ───╯
    "
    );
}

#[test]
fn layout_constrained_field_mutation() {
    assert_error!(
        r#"
        #![feature(rustc_attrs)]

        #[rustc_layout_scalar_valid_range_start(1)]
        struct NonZero(u32);

        fn main() {
            let mut x = unsafe { NonZero(1) };
            x.0 = 2;
            println!("{}", x.0);
        }
        "#,
        // The toolchain the tests are checked with no longer has the attribute that the
        // bundled `core` uses, so what it rejects is the attribute.
        rustc: "cannot find attribute `rustc_layout_scalar_valid_range_start` in this scope",
        @"
    Error: mutation of layout constrained field is unsafe and requires unsafe block
       ╭─[ main.rs:8:5 ]
       │
     8 │     x.0 = 2;
       │     ───┬───
       │        ╰───── mutation of layout constrained field
    ───╯
    "
    );
}

#[test]
fn layout_constrained_field_mutable_borrow() {
    assert_error!(
        r#"
        #![feature(rustc_attrs)]

        #[rustc_layout_scalar_valid_range_start(1)]
        struct NonZero(u32);

        fn main() {
            let mut x = unsafe { NonZero(1) };
            let r = &mut x.0;
            println!("{r}");
        }
        "#,
        // The toolchain the tests are checked with no longer has the attribute that the
        // bundled `core` uses, so what it rejects is the attribute.
        rustc: "cannot find attribute `rustc_layout_scalar_valid_range_start` in this scope",
        @"
    Error: mutation of layout constrained field is unsafe and requires unsafe block
       ╭─[ main.rs:8:13 ]
       │
     8 │     let r = &mut x.0;
       │             ────┬───
       │                 ╰───── mutation of layout constrained field
    ───╯
    "
    );
}

#[test]
fn unsafe_operations_in_unsafe_block() {
    assert_output(
        r#"
        unsafe fn danger() -> u32 {
            1
        }

        struct S;

        impl S {
            unsafe fn danger(&self) -> u32 {
                2
            }
        }

        union U {
            a: u32,
            b: f32,
        }

        static mut COUNTER: u32 = 0;

        fn main() {
            let x = 3;
            let p = &raw const x;
            let u = U { a: 4 };
            unsafe {
                println!("{}", danger());
                println!("{}", S.danger());
                println!("{}", *p);
                println!("{}", u.a);
                let U { a } = u;
                println!("{a}");
                COUNTER = 5;
                let counter = COUNTER;
                println!("{counter}");
                let f: unsafe fn() -> u32 = danger;
                println!("{}", f());
            }
        }
        "#,
        "
        1
        2
        3
        4
        4
        5
        1
        ",
    );
}

#[test]
fn unsafe_fn_body_is_unsafe_context() {
    assert_output(
        r#"
        unsafe fn danger() -> u32 {
            1
        }

        unsafe fn read(p: *const u32) -> u32 {
            *p + danger()
        }

        fn main() {
            let x = 1;
            println!("{}", unsafe { read(&x) });
        }
        "#,
        "
        2
        ",
    );
}

#[test]
fn closure_inherits_unsafe_context() {
    assert_output(
        r#"
        unsafe fn danger() -> u32 {
            1
        }

        fn main() {
            let x = 2;
            let p = &raw const x;
            let c = unsafe { || danger() + *p };
            println!("{}", c());
        }
        "#,
        "
        3
        ",
    );
}

#[test]
fn union_field_write_is_safe() {
    assert_output(
        r#"
        #[derive(Clone, Copy)]
        struct Pair {
            x: u16,
            y: u16,
        }

        union U {
            a: u32,
            pair: Pair,
        }

        fn main() {
            let mut u = U { a: 0 };
            u.a = 1;
            println!("{}", unsafe { u.a });
            u.pair.x = 2;
            u.pair.y = 3;
            println!("{}", unsafe { u.pair.x + u.pair.y });
        }
        "#,
        "
        1
        5
        ",
    );
}

#[test]
fn union_wildcard_pattern_is_safe() {
    assert_output(
        r#"
        union U {
            a: u32,
            b: f32,
        }

        fn main() {
            let u = U { a: 1 };
            let U { a: _ } = u;
            match u {
                U { b: _ } => println!("matched"),
            }
        }
        "#,
        "
        matched
        ",
    );
}

#[test]
fn static_mut_address_is_safe() {
    assert_output(
        r#"
        static mut COUNTER: u32 = 7;

        fn main() {
            let p = &raw mut COUNTER;
            let q = &raw const COUNTER;
            unsafe {
                *p += 1;
                println!("{}", *q);
            }
        }
        "#,
        "
        8
        ",
    );
}

#[test]
fn unsafe_fn_as_value_is_safe() {
    assert_output(
        r#"
        unsafe fn danger() -> u32 {
            1
        }

        fn safe() -> u32 {
            2
        }

        fn main() {
            let f = danger;
            let g: unsafe fn() -> u32 = safe;
            let h = safe as unsafe fn() -> u32;
            println!("{}", unsafe { f() + g() + h() });
        }
        "#,
        "
        5
        ",
    );
}

#[test]
fn safe_fn_in_unsafe_extern_block() {
    assert_output(
        r#"
        unsafe extern "C" {
            safe fn abs(x: i32) -> i32;
        }

        fn main() {
            let run = false;
            if run {
                abs(-1);
            }
            println!("ok");
        }
        "#,
        "
        ok
        ",
    );
}

#[test]
fn unsafe_impl_of_unsafe_trait() {
    assert_output(
        r#"
        unsafe trait Tr {
            fn get(&self) -> u32;
        }

        struct S;

        unsafe impl Tr for S {
            fn get(&self) -> u32 {
                1
            }
        }

        fn main() {
            println!("{}", S.get());
        }
        "#,
        "
        1
        ",
    );
}

#[test]
fn format_arguments_outlive_unsafe_block() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::string::String;

        fn main() {
            println!("{} {}", String::from("a"), [1, 2, 3].len());
            let s = format!("{:>3}|{}", 1, String::from("b"));
            println!("{s}");
        }
        "#,
        "
        a 3
          1|b
        ",
    );
}
