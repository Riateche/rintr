use crate::{assert_error, runner::assert_output};

#[test]
fn inherent_impl_in_fn_body() {
    assert_output(
        r#"
        fn main() {
            struct Local(u32);
            impl Local {
                fn get(&self) -> u32 {
                    self.0
                }
            }
            println!("{}", Local(5).get());
        }
        "#,
        "5",
    );
}

#[test]
fn trait_impl_in_fn_body() {
    assert_output(
        r#"
        trait Speak {
            fn speak(&self) -> u32;
        }

        fn main() {
            struct Local(u32);
            impl Speak for Local {
                fn speak(&self) -> u32 {
                    self.0 * 2
                }
            }
            println!("{}", Local(5).speak());
        }
        "#,
        "10",
    );
}

/// An `impl` exists as soon as it is declared, whether or not the body around it ever runs.
#[test]
fn impl_in_uncalled_fn_is_registered() {
    assert_output(
        r#"
        trait Speak {
            fn speak(&self) -> u32;
        }

        struct Dog;

        fn never_called() {
            impl Speak for Dog {
                fn speak(&self) -> u32 {
                    42
                }
            }
            impl Dog {
                fn bark(&self) -> u32 {
                    7
                }
            }
        }

        fn main() {
            println!("{}", Dog.speak());
            println!("{}", Dog.bark());
        }
        "#,
        "
        42
        7
        ",
    );
}

#[test]
fn self_type_in_fn_local_impl() {
    assert_output(
        r#"
        struct Outer(u32);

        fn main() {
            impl Outer {
                fn doubled(&self) -> Self {
                    Self(self.0 * 2)
                }
            }
            println!("{}", Outer(6).doubled().0);
        }
        "#,
        "12",
    );
}

/// A fn-local `impl` is global, so it applies to instantiations the declaring function
/// never produces.
#[test]
fn generic_impl_in_fn_body_applies_everywhere() {
    assert_output(
        r#"
        struct Wrap<A>(A);

        fn declare() -> Wrap<u32> {
            impl<A> Wrap<A> {
                fn inner(self) -> A {
                    self.0
                }
            }
            Wrap(9)
        }

        fn main() {
            println!("{}", declare().inner());
            println!("{}", Wrap("hi").inner());
        }
        "#,
        "
        9
        hi
        ",
    );
}

#[test]
fn impl_in_mod_in_fn_body() {
    assert_output(
        r#"
        fn main() {
            mod inner {
                pub struct T(pub u32);
                impl T {
                    pub fn v(&self) -> u32 {
                        self.0 + 1
                    }
                }
            }
            println!("{}", inner::T(4).v());
        }
        "#,
        "5",
    );
}

/// Every construct that opens a scope can hold an `impl`, not just a function body.
#[test]
fn impl_in_block_loop_match_and_closure() {
    assert_output(
        r#"
        struct S;

        fn main() {
            {
                impl S {
                    fn a(&self) -> u32 {
                        1
                    }
                }
            }
            loop {
                impl S {
                    fn b(&self) -> u32 {
                        2
                    }
                }
                break;
            }
            match 0 {
                _ => {
                    impl S {
                        fn c(&self) -> u32 {
                            3
                        }
                    }
                }
            }
            let f = || {
                impl S {
                    fn d(&self) -> u32 {
                        4
                    }
                }
            };
            f();
            println!("{}", S.a());
            println!("{}", S.b());
            println!("{}", S.c());
            println!("{}", S.d());
        }
        "#,
        "
        1
        2
        3
        4
        ",
    );
}

#[test]
fn impl_in_method_and_trait_default_bodies() {
    assert_output(
        r#"
        struct S;

        impl S {
            fn outer(&self) -> u32 {
                struct Inner(u32);
                impl Inner {
                    fn twice(&self) -> u32 {
                        self.0 * 2
                    }
                }
                Inner(3).twice()
            }
        }

        trait Tr {
            fn def(&self) -> u32 {
                struct Deep;
                impl Deep {
                    fn five(&self) -> u32 {
                        5
                    }
                }
                Deep.five()
            }
        }

        impl Tr for S {}

        fn main() {
            println!("{}", S.outer());
            println!("{}", S.def());
        }
        "#,
        "
        6
        5
        ",
    );
}

/// `const _` is nameable from nowhere and never evaluated, but the items in its initializer
/// are declarations like any others -- it is the shape a derive expansion comes in.
#[test]
fn impl_in_const_and_static_initializers() {
    assert_output(
        r#"
        struct S;

        const _: () = {
            impl S {
                fn from_anon_const(&self) -> u32 {
                    11
                }
            }
        };

        const C: u32 = {
            impl S {
                fn from_const_init(&self) -> u32 {
                    12
                }
            }
            13
        };

        static ST: u32 = {
            impl S {
                fn from_static_init(&self) -> u32 {
                    14
                }
            }
            15
        };

        fn main() {
            println!("{}", S.from_anon_const());
            println!("{}", S.from_const_init());
            println!("{}", S.from_static_init());
            println!("{}", C);
        }
        "#,
        "
        11
        12
        14
        13
        ",
    );
}

#[test]
fn fn_local_type_satisfies_trait_bound() {
    assert_output(
        r#"
        trait Tr {
            fn v(&self) -> u32;
        }

        fn show<T: Tr>(t: T) -> u32 {
            t.v()
        }

        fn main() {
            struct Hidden;
            impl Tr for Hidden {
                fn v(&self) -> u32 {
                    21
                }
            }
            println!("{}", show(Hidden));
        }
        "#,
        "21",
    );
}

/// A fn-local type cannot be named from outside the function, so the module-level one keeps
/// its meaning there.
#[test]
fn fn_local_type_shadows_module_level_one() {
    assert_output(
        r#"
        struct S;

        impl S {
            fn which(&self) -> u32 {
                1
            }
        }

        fn outside() -> u32 {
            S.which()
        }

        fn main() {
            struct S;
            impl S {
                fn which(&self) -> u32 {
                    2
                }
            }
            println!("{}", S.which());
            println!("{}", outside());
        }
        "#,
        "
        2
        1
        ",
    );
}

/// Privacy is module-granular: an `impl` written in a function body is as private as the
/// module it sits in, not as the function.
#[test]
fn fn_local_impl_is_private_to_its_module() {
    assert_output(
        r#"
        mod m {
            pub struct S;

            pub fn declare() {
                impl S {
                    fn hidden(&self) -> u32 {
                        31
                    }
                }
            }

            pub fn use_it() -> u32 {
                S.hidden()
            }
        }

        fn main() {
            println!("{}", m::use_it());
        }
        "#,
        "31",
    );
}

/// An item declared in a body shadows the enclosing function's generic parameter, so the
/// outer-item check never fires for it.
#[test]
fn fn_local_item_shadows_outer_generic_param() {
    assert_output(
        r#"
        fn f<T>(_t: T) {
            struct T(u32);
            impl T {
                fn v(&self) -> u32 {
                    self.0
                }
            }
            println!("{}", T(41).v());
        }

        fn main() {
            f(true);
        }
        "#,
        "41",
    );
}

#[test]
fn fn_local_impl_not_visible_outside_module() {
    assert_error!(
        r#"
        mod m {
            pub struct S;

            pub fn declare() {
                impl S {
                    fn hidden(&self) -> u32 {
                        31
                    }
                }
            }
        }

        fn main() {
            println!("{}", m::S.hidden());
        }
        "#,
        rustc: "method `hidden` is private",
        @r#"
    Error: no method `hidden` found for struct `crate::m::S` in the current scope
        ╭─[ main.rs:14:25 ]
        │
     14 │     println!("{}", m::S.hidden());
        │                         ───┬──
        │                            ╰──── unresolved name
        │
        ├─[ main.rs:14:25 ]
        │
      6 │             fn hidden(&self) -> u32 {
        │                ───┬──
        │                   ╰──── method `hidden` is unavailable:
        │
     14 │     println!("{}", m::S.hidden());
        │                         ───┬──
        │                            ╰──── method `hidden` is private
    ────╯
    "#
    );
}

#[test]
fn type_param_from_outer_fn() {
    assert_error!(
        r#"
        fn f<T>() {
            struct Local(T);
            let _x = Local(1u32);
        }

        fn main() {
            f::<u32>();
        }
        "#,
        rustc: "can't use generic parameters from outer item",
        @"
    Error: can't use generic parameters from outer item
       ╭─[ main.rs:2:18 ]
       │
     2 │     struct Local(T);
       │                  ┬
       │                  ╰── use of generic parameter from outer item
       │
       ├─[ main.rs:2:18 ]
       │
     1 │ fn f<T>() {
       │      ┬
       │      ╰── outer item's generic parameter declared here
    ───╯
    "
    );
}

#[test]
fn type_param_from_outer_fn_in_nested_fn() {
    assert_error!(
        r#"
        fn f<T>() {
            fn g(x: T) -> T {
                x
            }
            g(1u32);
        }

        fn main() {
            f::<u32>();
        }
        "#,
        rustc: "can't use generic parameters from outer item",
        @"
    Error: can't use generic parameters from outer item
       ╭─[ main.rs:2:13 ]
       │
     2 │     fn g(x: T) -> T {
       │             ┬
       │             ╰── use of generic parameter from outer item
       │
       ├─[ main.rs:2:13 ]
       │
     1 │ fn f<T>() {
       │      ┬
       │      ╰── outer item's generic parameter declared here
    ───╯
    "
    );
}

#[test]
fn const_param_from_outer_fn() {
    assert_error!(
        r#"
        fn f<const N: usize>() {
            struct Local([u8; N]);
            let _x = Local([0u8; 2]);
        }

        fn main() {
            f::<2>();
        }
        "#,
        rustc: "can't use generic parameters from outer item",
        @"
    Error: can't use generic parameters from outer item
       ╭─[ main.rs:2:23 ]
       │
     2 │     struct Local([u8; N]);
       │                       ┬
       │                       ╰── use of generic parameter from outer item
       │
       ├─[ main.rs:2:23 ]
       │
     1 │ fn f<const N: usize>() {
       │            ┬
       │            ╰── outer item's generic parameter declared here
    ───╯
    "
    );
}

#[test]
fn self_from_outer_impl() {
    assert_error!(
        r#"
        struct S;

        impl S {
            fn m() -> u32 {
                fn g() -> Self {
                    S
                }
                g();
                1
            }
        }

        fn main() {
            println!("{}", S::m());
        }
        "#,
        rustc: "can't use `Self` from outer item",
        @"
    Error: can't use `Self` from outer item
       ╭─[ main.rs:5:19 ]
       │
     5 │         fn g() -> Self {
       │                   ──┬─
       │                     ╰─── use of `Self` from outer item
    ───╯
    "
    );
}

#[test]
fn duplicate_items_in_fn_body() {
    assert_error!(
        r#"
        fn main() {
            struct S;
            struct S;
        }
        "#,
        rustc: "the name `S` is defined multiple times",
        @"
    Error: the name `S` is defined multiple times
       ╭─[ main.rs:3:12 ]
       │
     2 │     struct S;
       │            ┬
       │            ╰── previous definition of `S` here
     3 │     struct S;
       │            ┬
       │            ╰── `S` redefined here
    ───╯
    "
    );
}
