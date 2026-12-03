//! Tests for the mutability check: a place that is not mutable cannot be assigned to or
//! borrowed as mutable.

use crate::{assert_error, runner::assert_output};

#[test]
fn mutable_borrow_of_immutable_binding() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let r = &mut x;
            *r = 2;
        }
        "#,
        @"
    Error: cannot borrow `x` as mutable, as it is not declared as mutable
       ╭─[ main.rs:3:13 ]
       │
     3 │     let r = &mut x;
       │             ───┬──
       │                ╰──── cannot borrow as mutable
    ───╯
    "
    );
}

#[test]
fn raw_mutable_borrow_of_immutable_binding() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let p = &raw mut x;
            println!("{}", p.is_null());
        }
        "#,
        @"
    Error: cannot borrow `x` as mutable, as it is not declared as mutable
       ╭─[ main.rs:3:13 ]
       │
     3 │     let p = &raw mut x;
       │             ─────┬────
       │                  ╰────── cannot borrow as mutable
    ───╯
    "
    );
}

#[test]
fn mutable_borrow_of_field_of_immutable_binding() {
    assert_error!(
        r#"
        struct S {
            a: u32,
        }

        fn main() {
            let s = S { a: 1 };
            let r = &mut s.a;
            *r = 2;
        }
        "#,
        @"
    Error: cannot borrow `s.a` as mutable, as `s` is not declared as mutable
       ╭─[ main.rs:7:13 ]
       │
     7 │     let r = &mut s.a;
       │             ────┬───
       │                 ╰───── cannot borrow as mutable
    ───╯
    "
    );
}

#[test]
fn mut_self_method_on_immutable_binding() {
    assert_error!(
        r#"
        struct Counter {
            n: u32,
        }

        impl Counter {
            fn bump(&mut self) {
                self.n += 1;
            }
        }

        fn main() {
            let c = Counter { n: 0 };
            c.bump();
        }
        "#,
        @"
    Error: cannot borrow `c` as mutable, as it is not declared as mutable
        ╭─[ main.rs:13:5 ]
        │
     13 │     c.bump();
        │     ┬
        │     ╰── cannot borrow as mutable
    ────╯
    "
    );
}

#[test]
fn vec_push_on_immutable_binding() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        fn main() {
            let v = Vec::new();
            v.push(1);
        }
        "#,
        @"
    Error: cannot borrow `v` as mutable, as it is not declared as mutable
       ╭─[ main.rs:7:5 ]
       │
     7 │     v.push(1);
       │     ┬
       │     ╰── cannot borrow as mutable
    ───╯
    "
    );
}

#[test]
fn overloaded_compound_assignment_on_immutable_binding() {
    assert_error!(
        r#"
        use core::ops::AddAssign;

        struct Meters(u32);

        impl AddAssign for Meters {
            fn add_assign(&mut self, other: Meters) {
                self.0 += other.0;
            }
        }

        fn main() {
            let m = Meters(1);
            m += Meters(2);
        }
        "#,
        @"
    Error: cannot borrow `m` as mutable, as it is not declared as mutable
        ╭─[ main.rs:13:5 ]
        │
     13 │     m += Meters(2);
        │     ┬
        │     ╰── cannot borrow as mutable
    ────╯
    "
    );
}

#[test]
fn overloaded_index_assignment_on_immutable_binding() {
    assert_error!(
        r#"
        use core::ops::{Index, IndexMut};

        struct Pair(u32, u32);

        impl Index<bool> for Pair {
            type Output = u32;

            fn index(&self, second: bool) -> &u32 {
                if second { &self.1 } else { &self.0 }
            }
        }

        impl IndexMut<bool> for Pair {
            fn index_mut(&mut self, second: bool) -> &mut u32 {
                if second { &mut self.1 } else { &mut self.0 }
            }
        }

        fn main() {
            let p = Pair(1, 2);
            p[true] = 3;
        }
        "#,
        @"
    Error: cannot borrow `p` as mutable, as it is not declared as mutable
        ╭─[ main.rs:21:5 ]
        │
     21 │     p[true] = 3;
        │     ┬
        │     ╰── cannot borrow as mutable
    ────╯
    "
    );
}

#[test]
fn assignment_through_immutable_box() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let b = Box::new(1);
            *b = 2;
        }
        "#,
        @"
    Error: cannot assign to `*b`, as `b` is not declared as mutable
       ╭─[ main.rs:7:5 ]
       │
     7 │     *b = 2;
       │     ───┬──
       │        ╰──── cannot assign
    ───╯
    "
    );
}

#[test]
fn mutable_borrow_through_immutable_box() {
    assert_error!(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let b = Box::new(1);
            let r = &mut *b;
            *r = 2;
        }
        "#,
        @"
    Error: cannot borrow `*b` as mutable, as `b` is not declared as mutable
       ╭─[ main.rs:7:13 ]
       │
     7 │     let r = &mut *b;
       │             ───┬───
       │                ╰───── cannot borrow as mutable
    ───╯
    "
    );
}

#[test]
fn call_of_immutable_fn_mut_closure() {
    assert_error!(
        r#"
        fn main() {
            let mut count = 0;
            let bump = || count += 1;
            bump();
        }
        "#,
        @"
    Error: cannot borrow `bump` as mutable, as it is not declared as mutable
       ╭─[ main.rs:4:5 ]
       │
     4 │     bump();
       │     ──┬─
       │       ╰─── cannot borrow as mutable
    ───╯
    "
    );
}

#[test]
fn closure_mutably_borrows_immutable_capture() {
    assert_error!(
        r#"
        struct Counter {
            n: u32,
        }

        impl Counter {
            fn bump(&mut self) {
                self.n += 1;
            }
        }

        fn main() {
            let c = Counter { n: 0 };
            let mut bump = || c.bump();
            bump();
        }
        "#,
        @"
    Error: cannot borrow `c` as mutable, as it is not declared as mutable
        ╭─[ main.rs:13:23 ]
        │
     13 │     let mut bump = || c.bump();
        │                       ┬
        │                       ╰── cannot borrow as mutable
    ────╯
    "
    );
}

#[test]
fn closure_assigns_to_immutable_capture() {
    assert_error!(
        r#"
        fn main() {
            let count = 0;
            let mut set = || count = 1;
            set();
        }
        "#,
        @"
    Error: cannot assign to `count`, as it is not declared as mutable
       ╭─[ main.rs:3:22 ]
       │
     3 │     let mut set = || count = 1;
       │                      ────┬────
       │                          ╰────── cannot assign
    ───╯
    "
    );
}

#[test]
fn move_closure_assigns_to_immutable_capture() {
    assert_error!(
        r#"
        fn main() {
            let count = 0;
            let mut bump = move || count += 1;
            bump();
        }
        "#,
        @"
    Error: cannot assign to `count`, as it is not declared as mutable
       ╭─[ main.rs:3:28 ]
       │
     3 │     let mut bump = move || count += 1;
       │                            ─────┬────
       │                                 ╰────── cannot assign
    ───╯
    "
    );
}

#[test]
fn ref_mut_binding_of_immutable_binding() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let ref mut y = x;
            *y = 2;
        }
        "#,
        @"
    Error: cannot borrow `x` as mutable, as it is not declared as mutable
       ╭─[ main.rs:3:9 ]
       │
     3 │     let ref mut y = x;
       │         ────┬────
       │             ╰────── cannot borrow as mutable
    ───╯
    "
    );
}

#[test]
fn ref_mut_binding_in_match_of_immutable_binding() {
    assert_error!(
        r#"
        fn main() {
            let x = Some(1);
            match x {
                Some(ref mut v) => *v = 2,
                None => {}
            }
        }
        "#,
        @"
    Error: cannot borrow `x.0` as mutable, as `x` is not declared as mutable
       ╭─[ main.rs:4:14 ]
       │
     4 │         Some(ref mut v) => *v = 2,
       │              ────┬────
       │                  ╰────── cannot borrow as mutable
    ───╯
    "
    );
}

#[test]
fn ref_mut_binding_in_if_let_of_immutable_field() {
    assert_error!(
        r#"
        struct S {
            a: Option<u32>,
        }

        fn main() {
            let s = S { a: Some(1) };
            if let Some(ref mut v) = s.a {
                *v = 2;
            }
        }
        "#,
        @"
    Error: cannot borrow `s.a.0` as mutable, as `s` is not declared as mutable
       ╭─[ main.rs:7:17 ]
       │
     7 │     if let Some(ref mut v) = s.a {
       │                 ────┬────
       │                     ╰────── cannot borrow as mutable
    ───╯
    "
    );
}

#[test]
fn assignment_to_immutable_argument() {
    assert_error!(
        r#"
        fn set(x: u32) {
            x = 2;
        }

        fn main() {
            set(1);
        }
        "#,
        @"
    Error: cannot assign to immutable argument `x`
       ╭─[ main.rs:2:5 ]
       │
     2 │     x = 2;
       │     ──┬──
       │       ╰──── cannot assign to immutable argument
    ───╯
    "
    );
}

#[test]
fn mutable_borrow_of_immutable_argument() {
    assert_error!(
        r#"
        fn set(x: u32) {
            let r = &mut x;
            *r = 2;
        }

        fn main() {
            set(1);
        }
        "#,
        @"
    Error: cannot borrow `x` as mutable, as it is not declared as mutable
       ╭─[ main.rs:2:13 ]
       │
     2 │     let r = &mut x;
       │             ───┬──
       │                ╰──── cannot borrow as mutable
    ───╯
    "
    );
}

#[test]
fn mutation_of_immutable_self() {
    assert_error!(
        r#"
        struct Counter {
            n: u32,
        }

        impl Counter {
            fn bumped(self) -> u32 {
                self.n += 1;
                self.n
            }
        }

        fn main() {
            println!("{}", Counter { n: 0 }.bumped());
        }
        "#,
        @"
    Error: cannot assign to `self.n`, as `self` is not declared as mutable
       ╭─[ main.rs:7:9 ]
       │
     7 │         self.n += 1;
       │         ─────┬─────
       │              ╰─────── cannot assign
    ───╯
    "
    );
}

#[test]
fn second_assignment_to_immutable_binding() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            x = 2;
        }
        "#,
        @"
    Error: cannot assign twice to immutable variable `x`
       ╭─[ main.rs:3:5 ]
       │
     3 │     x = 2;
       │     ──┬──
       │       ╰──── cannot assign twice to immutable variable
    ───╯
    "
    );
}

#[test]
fn compound_assignment_to_immutable_binding() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            x += 2;
        }
        "#,
        @"
    Error: cannot assign twice to immutable variable `x`
       ╭─[ main.rs:3:5 ]
       │
     3 │     x += 2;
       │     ───┬──
       │        ╰──── cannot assign twice to immutable variable
    ───╯
    "
    );
}

#[test]
fn assignment_to_field_of_immutable_binding() {
    assert_error!(
        r#"
        struct S {
            a: u32,
        }

        fn main() {
            let s = S { a: 1 };
            s.a = 2;
        }
        "#,
        @"
    Error: cannot assign to `s.a`, as `s` is not declared as mutable
       ╭─[ main.rs:7:5 ]
       │
     7 │     s.a = 2;
       │     ───┬───
       │        ╰───── cannot assign
    ───╯
    "
    );
}

#[test]
fn compound_assignment_to_tuple_field_of_immutable_binding() {
    assert_error!(
        r#"
        fn main() {
            let t = (1, 2);
            t.0 += 1;
        }
        "#,
        @"
    Error: cannot assign to `t.0`, as `t` is not declared as mutable
       ╭─[ main.rs:3:5 ]
       │
     3 │     t.0 += 1;
       │     ────┬───
       │         ╰───── cannot assign
    ───╯
    "
    );
}

#[test]
fn assignment_to_element_of_immutable_array() {
    assert_error!(
        r#"
        fn main() {
            let a = [1, 2, 3];
            a[0] = 4;
        }
        "#,
        @"
    Error: cannot assign to `a[_]`, as `a` is not declared as mutable
       ╭─[ main.rs:3:5 ]
       │
     3 │     a[0] = 4;
       │     ────┬───
       │         ╰───── cannot assign
    ───╯
    "
    );
}

#[test]
fn mutable_borrow_of_element_of_immutable_array() {
    assert_error!(
        r#"
        fn main() {
            let a = [1, 2, 3];
            let r = &mut a[0];
            *r = 4;
        }
        "#,
        @"
    Error: cannot borrow `a[_]` as mutable, as `a` is not declared as mutable
       ╭─[ main.rs:3:13 ]
       │
     3 │     let r = &mut a[0];
       │             ────┬────
       │                 ╰────── cannot borrow as mutable
    ───╯
    "
    );
}

#[test]
fn assignment_to_pattern_binding() {
    assert_error!(
        r#"
        fn main() {
            let (a, b) = (1, 2);
            a = b;
        }
        "#,
        @"
    Error: cannot assign twice to immutable variable `a`
       ╭─[ main.rs:3:5 ]
       │
     3 │     a = b;
       │     ──┬──
       │       ╰──── cannot assign twice to immutable variable
    ───╯
    "
    );
}

#[test]
fn assignment_to_for_loop_binding() {
    assert_error!(
        r#"
        fn main() {
            for i in 0..2 {
                i = 5;
            }
        }
        "#,
        @"
    Error: cannot assign twice to immutable variable `i`
       ╭─[ main.rs:3:9 ]
       │
     3 │         i = 5;
       │         ──┬──
       │           ╰──── cannot assign twice to immutable variable
    ───╯
    "
    );
}

#[test]
fn assignment_to_match_binding() {
    assert_error!(
        r#"
        fn main() {
            match Some(1) {
                Some(v) => v = 2,
                None => {}
            }
        }
        "#,
        @"
    Error: cannot assign twice to immutable variable `v`
       ╭─[ main.rs:3:20 ]
       │
     3 │         Some(v) => v = 2,
       │                    ──┬──
       │                      ╰──── cannot assign twice to immutable variable
    ───╯
    "
    );
}

#[test]
fn assignment_through_shared_reference() {
    assert_error!(
        r#"
        fn main() {
            let mut x = 1;
            let r = &x;
            *r = 2;
            x = 3;
        }
        "#,
        @"
    Error: cannot assign to `*r`, which is behind a `&` reference
       ╭─[ main.rs:4:5 ]
       │
     4 │     *r = 2;
       │     ───┬──
       │        ╰──── cannot assign
    ───╯
    "
    );
}

#[test]
fn mutable_borrow_through_shared_reference() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let r = &x;
            let m = &mut *r;
            *m = 2;
        }
        "#,
        @"
    Error: cannot borrow `*r` as mutable, as it is behind a `&` reference
       ╭─[ main.rs:4:13 ]
       │
     4 │     let m = &mut *r;
       │             ───┬───
       │                ╰───── cannot borrow as mutable
    ───╯
    "
    );
}

#[test]
fn assignment_to_field_through_shared_reference() {
    assert_error!(
        r#"
        struct S {
            a: u32,
        }

        fn set(s: &S) {
            s.a = 2;
        }

        fn main() {
            set(&S { a: 1 });
        }
        "#,
        @"
    Error: cannot assign to `s.a`, which is behind a `&` reference
       ╭─[ main.rs:6:5 ]
       │
     6 │     s.a = 2;
       │     ───┬───
       │        ╰───── cannot assign
    ───╯
    "
    );
}

#[test]
fn mut_self_method_through_shared_reference() {
    assert_error!(
        r#"
        struct Counter {
            n: u32,
        }

        impl Counter {
            fn bump(&mut self) {
                self.n += 1;
            }
        }

        fn bump(c: &Counter) {
            c.bump();
        }

        fn main() {
            bump(&Counter { n: 0 });
        }
        "#,
        @"
    Error: cannot borrow `*c` as mutable, as it is behind a `&` reference
        ╭─[ main.rs:12:5 ]
        │
     12 │     c.bump();
        │     ┬
        │     ╰── cannot borrow as mutable
    ────╯
    "
    );
}

#[test]
fn mutation_in_shared_self_method() {
    assert_error!(
        r#"
        struct Counter {
            n: u32,
        }

        impl Counter {
            fn bump(&self) {
                self.n += 1;
            }
        }

        fn main() {
            Counter { n: 0 }.bump();
        }
        "#,
        @"
    Error: cannot assign to `self.n`, which is behind a `&` reference
       ╭─[ main.rs:7:9 ]
       │
     7 │         self.n += 1;
       │         ─────┬─────
       │              ╰─────── cannot assign
    ───╯
    "
    );
}

#[test]
fn assignment_to_element_through_shared_slice() {
    assert_error!(
        r#"
        fn set(s: &[u32]) {
            s[0] = 1;
        }

        fn main() {
            set(&[0]);
        }
        "#,
        @"
    Error: cannot assign to `s[_]`, which is behind a `&` reference
       ╭─[ main.rs:2:5 ]
       │
     2 │     s[0] = 1;
       │     ────┬───
       │         ╰───── cannot assign
    ───╯
    "
    );
}

#[test]
fn assignment_through_const_pointer() {
    assert_error!(
        r#"
        fn main() {
            let x = 1;
            let p = &raw const x;
            unsafe {
                *p = 2;
            }
        }
        "#,
        @"
    Error: cannot assign to `*p`, which is behind a `*const` pointer
       ╭─[ main.rs:5:9 ]
       │
     5 │         *p = 2;
       │         ───┬──
       │            ╰──── cannot assign
    ───╯
    "
    );
}

#[test]
fn mutable_borrow_of_immutable_static() {
    assert_error!(
        r#"
        static LIMIT: u32 = 1;

        fn main() {
            let r = &mut LIMIT;
            *r = 2;
        }
        "#,
        @"
    Error: cannot borrow immutable static item `LIMIT` as mutable
       ╭─[ main.rs:4:13 ]
       │
     4 │     let r = &mut LIMIT;
       │             ─────┬────
       │                  ╰────── cannot borrow as mutable
    ───╯
    "
    );
}

#[test]
fn assignment_to_immutable_static() {
    assert_error!(
        r#"
        static LIMIT: u32 = 1;

        fn main() {
            LIMIT = 2;
        }
        "#,
        @"
    Error: cannot assign to immutable static item `LIMIT`
       ╭─[ main.rs:4:5 ]
       │
     4 │     LIMIT = 2;
       │     ────┬────
       │         ╰────── cannot assign
    ───╯
    "
    );
}

#[test]
fn assignment_to_field_of_immutable_static() {
    assert_error!(
        r#"
        struct S {
            a: u32,
        }

        static LIMIT: S = S { a: 1 };

        fn main() {
            LIMIT.a = 2;
        }
        "#,
        @"
    Error: cannot assign to `LIMIT.a`, as `LIMIT` is an immutable static item
       ╭─[ main.rs:8:5 ]
       │
     8 │     LIMIT.a = 2;
       │     ─────┬─────
       │          ╰─────── cannot assign
    ───╯
    "
    );
}

#[test]
fn deferred_initialization_of_immutable_binding() {
    assert_output(
        r#"
        fn main() {
            let x;
            x = 1;
            let y: u32;
            if x == 1 {
                y = 2;
            } else {
                y = 3;
            }
            println!("{x} {y}");
        }
        "#,
        "
        1 2
        ",
    );
}

#[test]
fn mut_self_is_mutable() {
    assert_output(
        r#"
        struct Counter {
            n: u32,
        }

        impl Counter {
            fn bump(&mut self) {
                self.n += 1;
            }

            fn bumped(mut self) -> u32 {
                self.n += 1;
                self.bump();
                let r = &mut self;
                r.n += 1;
                self.n
            }
        }

        fn main() {
            println!("{}", Counter { n: 0 }.bumped());
        }
        "#,
        "
        3
        ",
    );
}

#[test]
fn mutation_through_immutable_binding_of_mutable_reference() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::vec::Vec;

        struct S {
            a: u32,
        }

        fn fill(v: &mut Vec<u32>, s: &mut S, n: &mut u32, a: &mut [u32; 2]) {
            v.push(1);
            v[0] += 1;
            s.a = 2;
            let r = &mut s.a;
            *r += 1;
            *n = 4;
            *n += 1;
            a[1] = 6;
        }

        fn main() {
            let mut v = Vec::new();
            let mut s = S { a: 0 };
            let mut n = 0;
            let mut a = [0, 0];
            fill(&mut v, &mut s, &mut n, &mut a);
            println!("{} {} {} {}", v[0], s.a, n, a[1]);
        }
        "#,
        "
        2 3 5 6
        ",
    );
}

#[test]
fn mutable_binding_modes() {
    assert_output(
        r#"
        struct Point {
            x: u32,
            y: u32,
        }

        fn main() {
            let mut p = Point { x: 1, y: 2 };
            let Point {
                ref mut x,
                y: mut y,
            } = p;
            *x += 10;
            y += 20;
            println!("{} {}", p.x, y);

            let mut pair = (1, 2);
            let (a, b) = &mut pair;
            *a += 1;
            *b += 1;
            println!("{} {}", pair.0, pair.1);

            let mut opt = Some(1);
            if let Some(v) = &mut opt {
                *v += 1;
            }
            match opt {
                Some(ref mut v) => *v += 1,
                None => {}
            }
            println!("{}", opt.unwrap());
        }
        "#,
        "
        11 22
        2 3
        3
        ",
    );
}

#[test]
fn mutable_box_and_array() {
    assert_output(
        r#"
        extern crate alloc;

        use alloc::boxed::Box;

        fn main() {
            let mut b = Box::new(1);
            *b = 2;
            let r = &mut *b;
            *r += 1;
            let mut a = [1, 2, 3];
            a[0] = 4;
            let e = &mut a[1];
            *e += 1;
            println!("{} {} {}", b, a[0], a[1]);
        }
        "#,
        "
        3 4 3
        ",
    );
}

#[test]
fn mutable_closures() {
    assert_output(
        r#"
        fn run(mut f: impl FnMut()) {
            f();
            f();
        }

        fn main() {
            let mut count = 0;
            let mut bump = || count += 1;
            bump();
            run(bump);
            println!("{count}");

            let mut total = 0;
            let r = &mut total;
            let mut add = || *r += 5;
            add();
            println!("{total}");

            let start = 1;
            let mut next = move || {
                let mut n = start;
                n += 1;
                n
            };
            println!("{}", next());
        }
        "#,
        "
        3
        5
        2
        ",
    );
}

#[test]
fn mutable_static_and_interior_place() {
    assert_output(
        r#"
        static mut COUNTER: u32 = 0;

        fn main() {
            let x = 1;
            let p = &raw const x as *mut u32;
            println!("{}", p.is_null());
            unsafe {
                COUNTER = 1;
                COUNTER += 1;
                let c = COUNTER;
                println!("{c}");
            }
            let mut y = 0;
            let q = &raw mut y;
            unsafe {
                *q = 5;
            }
            println!("{y}");
        }
        "#,
        "
        false
        2
        5
        ",
    );
}

#[test]
fn mutable_borrow_of_temporary() {
    assert_output(
        r#"
        struct Counter {
            n: u32,
        }

        impl Counter {
            fn bump(&mut self) -> u32 {
                self.n += 1;
                self.n
            }
        }

        fn make() -> Counter {
            Counter { n: 1 }
        }

        fn main() {
            println!("{}", make().bump());
            println!("{}", Counter { n: 5 }.bump());
        }
        "#,
        "
        2
        6
        ",
    );
}
