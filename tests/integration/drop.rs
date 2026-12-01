//! Dropping values: when a value goes out of scope, and what runs when it does.
//!
//! Every droppable value in these tests prints an identifying number from its `Drop` impl,
//! so the expected output is the drop schedule written out in order. Values that are never
//! dropped -- moved away, or never initialized -- simply never print.

use crate::{assert_error, runner::assert_output};

#[test]
fn struct_drop_at_the_end() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", 1);
            }
        }

        fn main() {
            let s = S(0);
        }
        "#,
        "
        1
        ",
    );
}

#[test]
fn struct_drop_after_move() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", 1);
            }
        }

        fn main() {
            let s = S(0);
            let t = s;
        }
        "#,
        "
        1
        ",
    );
}

#[test]
fn struct_drop_in_fn() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct S(u32);

        fn f(s: S) {
            println!("{:?}", &s);
        }

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", 1);
            }
        }

        fn main() {
            let s = S(55);
            f(s);
            println!("{}", 2);
        }
        "#,
        "
        S(55)
        1
        2
        ",
    );
}

#[test]
fn drop_order_is_reverse_of_declaration() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let a = S(1);
            let b = S(2);
            let c = S(3);
            println!("{}", 100);
        }
        "#,
        "
        100
        3
        2
        1
        ",
    );
}

#[test]
fn drop_at_end_of_nested_block() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let a = S(1);
            {
                let b = S(2);
                println!("{}", 50);
            }
            println!("{}", 100);
        }
        "#,
        "
        50
        2
        100
        1
        ",
    );
}

#[test]
fn shadowed_binding_is_dropped_separately() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let s = S(1);
            let s = S(2);
            println!("{}", 100);
        }
        "#,
        "
        100
        2
        1
        ",
    );
}

#[test]
fn temporary_is_dropped_at_end_of_statement() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn f(s: &S) -> u32 {
            s.0 * 2
        }

        fn main() {
            println!("{}", f(&S(1)));
            println!("{}", 100);
        }
        "#,
        "
        2
        1
        100
        ",
    );
}

#[test]
fn multiple_temporaries_are_dropped_in_reverse_order() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn f(a: &S, b: &S) -> u32 {
            a.0 + b.0
        }

        fn main() {
            println!("{}", f(&S(1), &S(2)));
            println!("{}", 100);
        }
        "#,
        "
        3
        2
        1
        100
        ",
    );
}

#[test]
fn value_of_expression_statement_is_dropped() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            S(1);
            println!("{}", 100);
        }
        "#,
        "
        1
        100
        ",
    );
}

#[test]
fn let_underscore_drops_immediately() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let _ = S(1);
            let b = S(2);
            println!("{}", 100);
        }
        "#,
        "
        1
        100
        2
        ",
    );
}

#[test]
fn temporary_in_block_is_dropped_before_block_value_is_used() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn size(s: &S) -> u32 {
            println!("{}", 50);
            s.0 * 2
        }

        fn main() {
            let x = {
                let s = S(1);
                size(&s)
            };
            println!("{}", x);
            println!("{}", 100);
        }
        "#,
        "
        50
        1
        2
        100
        ",
    );
}

#[test]
fn struct_fields_are_dropped_in_declaration_order() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct P {
            a: S,
            b: S,
        }

        fn main() {
            let p = P { a: S(1), b: S(2) };
            println!("{}", 100);
        }
        "#,
        "
        100
        1
        2
        ",
    );
}

#[test]
fn drop_impl_runs_before_fields_are_dropped() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct P {
            a: S,
            b: S,
        }

        impl Drop for P {
            fn drop(&mut self) {
                println!("{}", 9);
            }
        }

        fn main() {
            let p = P { a: S(1), b: S(2) };
            println!("{}", 100);
        }
        "#,
        "
        100
        9
        1
        2
        ",
    );
}

#[test]
fn nested_structs_are_dropped_outermost_first() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct Inner {
            s: S,
        }

        struct Middle {
            inner: Inner,
        }

        impl Drop for Middle {
            fn drop(&mut self) {
                println!("{}", 8);
            }
        }

        struct Outer {
            middle: Middle,
        }

        fn main() {
            let o = Outer {
                middle: Middle {
                    inner: Inner { s: S(1) },
                },
            };
            println!("{}", 100);
        }
        "#,
        "
        100
        8
        1
        ",
    );
}

#[test]
fn tuple_fields_are_dropped() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let t = (S(1), S(2));
            println!("{}", 100);
        }
        "#,
        "
        100
        1
        2
        ",
    );
}

#[test]
fn drop_impl_can_read_fields() {
    assert_output(
        r#"
        struct P {
            a: u32,
            b: u32,
        }

        impl Drop for P {
            fn drop(&mut self) {
                println!("{}", self.a);
                println!("{}", self.b);
            }
        }

        fn main() {
            let p = P { a: 1, b: 2 };
            println!("{}", 100);
        }
        "#,
        "
        100
        1
        2
        ",
    );
}

#[test]
fn drop_impl_can_mutate_self() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                self.0 = self.0 + 1;
                println!("{}", self.0);
            }
        }

        fn main() {
            let s = S(1);
        }
        "#,
        "
        2
        ",
    );
}

#[test]
fn drop_impl_can_create_and_drop_values() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct P(u32);

        impl Drop for P {
            fn drop(&mut self) {
                let s = S(1);
                println!("{}", 50);
            }
        }

        fn main() {
            let p = P(0);
            println!("{}", 100);
        }
        "#,
        "
        100
        50
        1
        ",
    );
}

#[test]
fn enum_drops_only_fields_of_the_active_variant() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        enum E {
            A(S),
            B(S),
        }

        fn main() {
            let e = E::B(S(2));
            println!("{}", 100);
        }
        "#,
        "
        100
        2
        ",
    );
}

#[test]
fn enum_unit_variant_has_nothing_to_drop() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        enum E {
            A(S),
            B,
        }

        fn main() {
            let e = E::B;
            println!("{}", 100);
        }
        "#,
        "
        100
        ",
    );
}

#[test]
fn enum_drop_impl_runs_before_variant_fields() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        enum E {
            A(S),
            B,
        }

        impl Drop for E {
            fn drop(&mut self) {
                println!("{}", 9);
            }
        }

        fn main() {
            let e = E::A(S(1));
            println!("{}", 100);
        }
        "#,
        "
        100
        9
        1
        ",
    );
}

#[test]
fn option_drops_payload_of_some() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let o: Option<S> = Some(S(1));
            println!("{}", 100);
        }
        "#,
        "
        100
        1
        ",
    );
}

#[test]
fn option_none_has_nothing_to_drop() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let o: Option<S> = None;
            println!("{}", 100);
        }
        "#,
        "
        100
        ",
    );
}

#[test]
fn generic_struct_drops_its_payload() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct G<T> {
            v: T,
        }

        fn main() {
            let g: G<S> = G { v: S(1) };
            println!("{}", 100);
        }
        "#,
        "
        100
        1
        ",
    );
}

#[test]
fn generic_struct_drop_impl_runs_before_payload() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct G<T> {
            v: T,
        }

        impl<T> Drop for G<T> {
            fn drop(&mut self) {
                println!("{}", 9);
            }
        }

        fn main() {
            let g: G<S> = G { v: S(1) };
            println!("{}", 100);
        }
        "#,
        "
        100
        9
        1
        ",
    );
}

#[test]
fn function_arguments_are_dropped_in_reverse_order() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn f(a: S, b: S) {
            println!("{}", 50);
        }

        fn main() {
            f(S(1), S(2));
            println!("{}", 100);
        }
        "#,
        "
        50
        2
        1
        100
        ",
    );
}

#[test]
fn argument_is_dropped_before_call_result_is_used() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn f(s: S) -> u32 {
            println!("{}", 50);
            7
        }

        fn main() {
            println!("{}", f(S(1)));
            println!("{}", 100);
        }
        "#,
        "
        50
        1
        7
        100
        ",
    );
}

#[test]
fn generic_function_drops_its_argument() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn consume<T>(t: T) {
            println!("{}", 50);
        }

        fn main() {
            consume(S(1));
            println!("{}", 100);
        }
        "#,
        "
        50
        1
        100
        ",
    );
}

#[test]
fn method_taking_self_by_value_drops_the_receiver() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        impl S {
            fn consume(self) {
                println!("{}", 50);
            }
        }

        fn main() {
            let s = S(1);
            s.consume();
            println!("{}", 100);
        }
        "#,
        "
        50
        1
        100
        ",
    );
}

#[test]
fn method_taking_self_by_reference_does_not_drop_the_receiver() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        impl S {
            fn peek(&self) {
                println!("{}", 50);
            }
        }

        fn main() {
            let s = S(1);
            s.peek();
            println!("{}", 100);
        }
        "#,
        "
        50
        100
        1
        ",
    );
}

#[test]
fn reference_argument_does_not_move() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn f(s: &S) {
            println!("{}", 50);
        }

        fn main() {
            let s = S(1);
            f(&s);
            f(&s);
            println!("{}", 100);
        }
        "#,
        "
        50
        50
        100
        1
        ",
    );
}

#[test]
fn copy_type_is_not_moved_by_a_call() {
    assert_output(
        r#"
        fn f(x: u32) -> u32 {
            x
        }

        fn main() {
            let x = 5u32;
            let y = f(x);
            println!("{}", x);
            println!("{}", y);
        }
        "#,
        "
        5
        5
        ",
    );
}

#[test]
fn struct_implementing_copy_is_not_moved_by_a_call() {
    assert_output(
        r#"
        struct C(u32);

        impl Clone for C {
            fn clone(&self) -> C {
                C(self.0)
            }
        }

        impl Copy for C {}

        fn f(c: C) -> u32 {
            c.0
        }

        fn main() {
            let c = C(1);
            println!("{}", f(c));
            println!("{}", f(c));
        }
        "#,
        "
        1
        1
        ",
    );
}

#[test]
fn moving_into_a_struct_literal_transfers_the_drop() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct P {
            a: S,
        }

        fn main() {
            let s = S(1);
            let p = P { a: s };
            println!("{}", 100);
        }
        "#,
        "
        100
        1
        ",
    );
}

#[test]
fn value_moved_in_a_taken_branch_is_dropped_by_the_callee() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn f(s: S) {
            println!("{}", 50);
        }

        fn main() {
            let s = S(1);
            if true {
                f(s);
            }
            println!("{}", 100);
        }
        "#,
        "
        50
        1
        100
        ",
    );
}

#[test]
fn value_kept_by_an_untaken_branch_is_dropped_at_the_end_of_scope() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn f(s: S) {
            println!("{}", 50);
        }

        fn main() {
            let s = S(1);
            if false {
                f(s);
            }
            println!("{}", 100);
        }
        "#,
        "
        100
        1
        ",
    );
}

#[test]
fn binding_that_was_never_initialized_is_not_dropped() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let s;
            if false {
                s = S(1);
            }
            println!("{}", 100);
        }
        "#,
        "
        100
        ",
    );
}

#[test]
fn binding_initialized_in_a_nested_scope_is_dropped_by_its_own_scope() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let s;
            {
                s = S(1);
                println!("{}", 50);
            }
            println!("{}", 100);
        }
        "#,
        "
        50
        100
        1
        ",
    );
}

#[test]
fn binding_reinitialized_after_a_move_is_dropped_again() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn f(s: S) {
            println!("{}", 50);
        }

        fn main() {
            let mut s = S(1);
            f(s);
            s = S(2);
            println!("{}", 100);
        }
        "#,
        "
        50
        1
        100
        2
        ",
    );
}

#[test]
fn loop_body_drops_its_locals_on_every_iteration() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let mut i = 0u32;
            while i < 3 {
                let s = S(i);
                i = i + 1;
            }
            println!("{}", 100);
        }
        "#,
        "
        0
        1
        2
        100
        ",
    );
}

#[test]
fn continue_drops_the_locals_of_the_iteration() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let mut i = 0u32;
            while i < 2 {
                let s = S(i);
                i = i + 1;
                continue;
            }
            println!("{}", 100);
        }
        "#,
        "
        0
        1
        100
        ",
    );
}

#[test]
fn break_drops_the_locals_of_the_loop_body() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            loop {
                let s = S(1);
                println!("{}", 50);
                break;
            }
            println!("{}", 100);
        }
        "#,
        "
        50
        1
        100
        ",
    );
}

#[test]
fn labeled_break_drops_locals_of_every_loop_it_leaves() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            'outer: loop {
                let a = S(1);
                loop {
                    let b = S(2);
                    break 'outer;
                }
            }
            println!("{}", 100);
        }
        "#,
        "
        2
        1
        100
        ",
    );
}

/// The item is moved out of the `Option` that `next` returned, so it is the binding that
/// owns it and the binding is what gets dropped -- once per iteration, and before the
/// iterator the loop is done with.
#[test]
fn for_loop_drops_the_item_each_iteration() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct Gen(u32);

        impl Iterator for Gen {
            type Item = S;

            fn next(&mut self) -> Option<S> {
                if self.0 == 2 {
                    return None;
                }
                self.0 = self.0 + 1;
                Some(S(self.0))
            }
        }

        impl Drop for Gen {
            fn drop(&mut self) {
                println!("{}", 90);
            }
        }

        fn main() {
            for s in Gen(0) {
                println!("{}", 50);
            }
            println!("{}", 100);
        }
        "#,
        "
        50
        1
        50
        2
        90
        100
        ",
    );
}

/// A `break` leaves the loop without asking `next` again, so the item in hand and the
/// iterator are both dropped on the way out.
#[test]
fn break_out_of_for_loop_drops_the_item_and_the_iterator() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct Gen(u32);

        impl Iterator for Gen {
            type Item = S;

            fn next(&mut self) -> Option<S> {
                self.0 = self.0 + 1;
                Some(S(self.0))
            }
        }

        impl Drop for Gen {
            fn drop(&mut self) {
                println!("{}", 90);
            }
        }

        fn main() {
            for s in Gen(0) {
                println!("{}", 50);
                break;
            }
            println!("{}", 100);
        }
        "#,
        "
        50
        1
        90
        100
        ",
    );
}

#[test]
fn early_return_drops_only_initialized_locals() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn f() {
            let a = S(1);
            if true {
                return;
            }
            let b = S(2);
        }

        fn main() {
            f();
            println!("{}", 100);
        }
        "#,
        "
        1
        100
        ",
    );
}

#[test]
fn matching_with_a_wildcard_does_not_move_the_scrutinee() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        enum E {
            A(S),
            B,
        }

        fn main() {
            let e = E::A(S(1));
            match e {
                E::A(_) => println!("{}", 50),
                E::B => println!("{}", 60),
            }
            println!("{}", 100);
        }
        "#,
        "
        50
        100
        1
        ",
    );
}

#[test]
fn partially_moved_struct_drops_only_the_fields_it_still_owns() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct P {
            a: S,
            b: S,
        }

        fn f(s: S) {
            println!("{}", 50);
        }

        fn main() {
            let p = P { a: S(1), b: S(2) };
            f(p.a);
            println!("{}", 100);
        }
        "#,
        "
        50
        1
        100
        2
        ",
    );
}

#[test]
fn partially_moved_tuple_drops_only_the_fields_it_still_owns() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn f(s: S) {
            println!("{}", 50);
        }

        fn main() {
            let t = (S(1), S(2));
            f(t.0);
            println!("{}", 100);
        }
        "#,
        "
        50
        1
        100
        2
        ",
    );
}

#[test]
fn field_not_moved_out_is_still_readable() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct P {
            a: S,
            b: u32,
        }

        fn f(s: S) {
            println!("{}", 50);
        }

        fn main() {
            let p = P { a: S(1), b: 7 };
            f(p.a);
            println!("{}", p.b);
        }
        "#,
        "
        50
        1
        7
        ",
    );
}

#[test]
fn field_reassigned_after_a_move_is_dropped_again() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct P {
            a: S,
            b: S,
        }

        fn f(s: S) {
            println!("{}", 50);
        }

        fn main() {
            let mut p = P { a: S(1), b: S(2) };
            f(p.a);
            p.a = S(3);
            println!("{}", 100);
        }
        "#,
        "
        50
        1
        100
        3
        2
        ",
    );
}

/// Rust has no way to build a struct, variant or tuple one field at a time, so a field can only
/// be written into a value that is already there. Writing one into a value that is not is
/// rejected, which is also why an assignment needs no initialization flag of its own.
#[test]
fn field_by_field_initialization_is_rejected() {
    assert_error!(
        r#"
        struct S(u32);

        struct P {
            a: S,
            b: S,
        }

        fn main() {
            let mut p: P;
            p.a = S(1);
            p.b = S(2);
        }
        "#,
        rustc: "partially assigned binding `p` isn't fully initialized",
        @"
    Error: cannot assign to `p.a` while binding `p` is uninitialized
        ╭─[ main.rs:10:5 ]
        │
     10 │     p.a = S(1);
        │     ─────┬────
        │          ╰────── uninitialized
    ────╯
    "
    );
}

#[test]
fn use_of_moved_binding() {
    assert_error!(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn f(s: S) {}

        fn main() {
            let s = S(1);
            f(s); // first
            f(s); // second
        }
        "#,
        rustc: "use of moved value: `s`",
        @"
    Error: attempt to use binding `s` without initializing it
        ╭─[ main.rs:14:7 ]
        │
     14 │     f(s); // second
        │       ┬
        │       ╰── uninitialized
    ────╯
    "
    );
}

#[test]
fn read_of_moved_binding() {
    assert_error!(
        r#"
        #[derive(Debug)]
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn f(s: S) {}

        fn main() {
            let s = S(1);
            f(s);
            println!("{:?}", &s);
        }
        "#,
        rustc: "borrow of moved value: `s`",
        @r#"
    Error: attempt to use binding `s` without initializing it
        ╭─[ main.rs:15:23 ]
        │
     15 │     println!("{:?}", &s);
        │                       ┬
        │                       ╰── uninitialized
    ────╯
    "#
    );
}

#[test]
fn use_of_moved_field() {
    assert_error!(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct P {
            a: S,
            b: S,
        }

        fn f(s: S) {}

        fn main() {
            let p = P { a: S(1), b: S(2) };
            f(p.a); // first
            f(p.a); // second
        }
        "#,
        rustc: "use of moved value: `p.a`",
        @"
    Error: attempt to use `p.a` without initializing it
        ╭─[ main.rs:19:7 ]
        │
     19 │     f(p.a); // second
        │       ─┬─
        │        ╰─── uninitialized
    ────╯
    "
    );
}

#[test]
fn use_of_partially_moved_struct_as_a_whole() {
    assert_error!(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct P {
            a: S,
            b: S,
        }

        fn f(s: S) {}
        fn g(p: P) {}

        fn main() {
            let p = P { a: S(1), b: S(2) };
            f(p.a);
            g(p);
        }
        "#,
        rustc: "use of partially moved value: `p`",
        @"
    Error: attempt to use binding `p` without initializing it
        ╭─[ main.rs:20:7 ]
        │
     20 │     g(p);
        │       ┬
        │       ╰── uninitialized
    ────╯
    "
    );
}

#[test]
fn move_out_of_type_implementing_drop() {
    assert_error!(
        r#"
        struct S(u32);

        struct P {
            a: S,
        }

        impl Drop for P {
            fn drop(&mut self) {
                println!("{}", 9);
            }
        }

        fn f(s: S) {}

        fn main() {
            let p = P { a: S(1) };
            f(p.a);
        }
        "#,
        rustc: "cannot move out of type `P`, which implements the `Drop` trait",
        @"
    Error: cannot partially move out of struct `crate::P` that implements `Drop`
        ╭─[ main.rs:17:7 ]
        │
     17 │     f(p.a);
        │       ─┬─
        │        ╰─── partially uninitialized
    ────╯
    "
    );
}

/// Handing on a `&mut` field reborrows it rather than moving it, so the value it was read
/// out of is still whole when its own `Drop` runs.
#[test]
fn passing_on_a_mutable_reference_field_leaves_the_value_whole() {
    assert_output(
        r#"
        struct S {
            n: u32,
        }

        impl S {
            fn get(&mut self) -> u32 {
                self.n
            }
        }

        struct G<'a> {
            r: &'a mut S,
        }

        impl<'a> Drop for G<'a> {
            fn drop(&mut self) {
                println!("{}", 9);
            }
        }

        fn take(r: &mut S) -> u32 {
            r.n
        }

        fn main() {
            let mut s = S { n: 1 };
            let g = G { r: &mut s };
            println!("{}", take(g.r));
            println!("{}", g.r.get());
        }
        "#,
        "
        1
        1
        9
        ",
    );
}

/// A `&mut` field really moved out is still rejected: `let` without a coercion site moves
/// the reference.
#[test]
fn moving_a_mutable_reference_field_out_of_a_drop_type_is_rejected() {
    assert_error!(
        r#"
        struct S {
            n: u32,
        }

        struct G<'a> {
            r: &'a mut S,
        }

        impl<'a> Drop for G<'a> {
            fn drop(&mut self) {
                println!("{}", 9);
            }
        }

        fn main() {
            let mut s = S { n: 1 };
            let g = G { r: &mut s };
            let moved = g.r;
            println!("{}", moved.n);
        }
        "#,
        rustc: "cannot move out of type `G<'_>`, which implements the `Drop` trait",
        @"
    Error: cannot partially move out of struct `crate::G` that implements `Drop`
        ╭─[ main.rs:18:17 ]
        │
     18 │     let moved = g.r;
        │                 ─┬─
        │                  ╰─── partially uninitialized
    ────╯
    "
    );
}

/// Assigning a field of a value that is whole is not taking it apart: the old field is dropped,
/// the new one takes its place, and the value is still whole when its own `Drop` runs.
#[test]
fn field_assignment_on_a_whole_value_implementing_drop() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        struct P {
            a: S,
        }

        impl Drop for P {
            fn drop(&mut self) {
                println!("{}", 9);
            }
        }

        fn main() {
            let mut p = P { a: S(1) };
            p.a = S(2);
            println!("{}", 100);
        }
        "#,
        "
        1
        100
        9
        2
        ",
    );
}

#[test]
fn generic_local_is_dropped_once_instantiated() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn hold<T>(value: T) {
            let kept = value;
            println!("{}", 50);
        }

        fn main() {
            hold(S(1));
            hold(7_u32);
            println!("{}", 100);
        }
        "#,
        "
        50
        1
        50
        100
        ",
    );
}

// TODO: improve error message: a move into another binding should report the second use
// the way a move into a call does.
#[test]
fn move_of_moved_binding_into_another_binding() {
    assert_error!(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let s = S(1);
            let t = s;
            let u = s;
        }
        "#,
        rustc: "use of moved value: `s`",
        @"
    Error: attempt to use binding `s` without initializing it
        ╭─[ main.rs:12:13 ]
        │
     12 │     let u = s;
        │             ┬
        │             ╰── uninitialized
    ────╯
    "
    );
}

// Assignment over an initialized binding must drop the old value first.
#[test]
fn assignment_drops_the_previous_value() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let mut s = S(1);
            s = S(2);
            println!("{}", 100);
        }
        "#,
        "
        1
        100
        2
        ",
    );
}

// A by-value binding in a match arm owns the value and drops it when the arm ends.
#[test]
fn match_arm_binding_is_dropped_at_the_end_of_the_arm() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        enum E {
            A(S),
        }

        fn main() {
            let e = E::A(S(1));
            match e {
                E::A(s) => println!("{}", 50),
            }
            println!("{}", 100);
        }
        "#,
        "
        50
        1
        100
        ",
    );
}

// A match arm is a terminating scope: a temporary its body needed is dropped when the arm
// ends, and an arm that never ran leaves nothing behind. These are the arm's own
// temporaries, which its body's block owns -- not the pattern's bindings.
#[test]
fn match_arm_temporary_is_dropped_at_the_end_of_the_arm() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn size(s: &S) -> u32 {
            50
        }

        enum E {
            A,
            B,
        }

        fn main() {
            let e = E::B;
            let n = match e {
                E::A => size(&S(1)),
                E::B => size(&S(2)),
            };
            println!("{}", n);
        }
        "#,
        "
        2
        50
        ",
    );
}

// Returning a local moves it out of the callee: it is dropped by the caller, not on return.
#[test]
fn returning_a_local_moves_it_to_the_caller() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn f() -> S {
            let s = S(1);
            s
        }

        fn main() {
            let r = f();
            println!("{}", 100);
        }
        "#,
        "
        100
        1
        ",
    );
}

// Destructuring moves each field into its own binding; each is dropped at the end of scope.
#[test]
fn destructuring_let_moves_each_field() {
    assert_output(
        r#"
        #[derive(Debug)]
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let (a, b) = (S(1), S(2));
            println!("{:?}", &a);
            println!("{:?}", &b);
            println!("{}", 100);
        }
        "#,
        "
        S(1)
        S(2)
        100
        2
        1
        ",
    );
}

/// Leaving a labeled block with `break 'a x` drops what the block owns, and does so on the
/// way out of every block it passes through.
#[test]
fn labeled_block_break_drops_locals() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let x: u32 = 'a: {
                let outer = S(1);
                'b: {
                    let inner = S(2);
                    if outer.0 == 1 {
                        break 'a 10;
                    }
                    break 'b;
                }
                println!("{}", 99);
                20
            };
            println!("{}", x);

            let y: u32 = 'c: {
                let s = S(3);
                break 'c s.0 + 100;
            };
            println!("{}", y);
        }
        "#,
        "
        2
        1
        10
        3
        103
        ",
    );
}

/// A tuple is `Copy` only when every field is, and so is anything built on it, such as an
/// `Option` of one. Taken as `Copy`, moving the value would leave the original behind to be
/// dropped as well.
#[test]
fn move_enum_of_tuple_with_drop() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let a: Option<(u8, S)> = Some((0, S(1)));
            drop(a);
            let b: Result<(S,), ()> = Ok((S(2),));
            let c = b;
            let d = c;
            println!("{}", 0);
        }
        "#,
        "
        1
        0
        2
        ",
    );
}

/// The other side of the same rule: a tuple of `Copy` fields keeps an `Option` of it `Copy`.
#[test]
fn copy_enum_of_copy_tuple() {
    assert_output(
        r#"
        fn main() {
            let a = Some(((1u8, true), (2u16, 3u32)));
            let b = a;
            println!("{:?}", a);
            println!("{:?}", b);
        }
        "#,
        "
        Some(((1, true), (2, 3)))
        Some(((1, true), (2, 3)))
        ",
    );
}

#[test]
fn use_of_moved_enum_of_tuple() {
    assert_error!(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let a = Some((0u8, S(1)));
            let b = a;
            let c = a;
        }
        "#,
        rustc: "use of moved value: `a`",
        @"
    Error: attempt to use binding `a` without initializing it
        ╭─[ main.rs:12:13 ]
        │
     12 │     let c = a;
        │             ┬
        │             ╰── uninitialized
    ────╯
    "
    );
}

/// Each argument is dropped after the bindings of its pattern, and arguments are dropped in
/// reverse order, after the locals of the body.
#[test]
fn argument_patterns_drop_order() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn f((x, _): (S, S), (_, y): (S, S), z: S) {
            let _local = S(5);
            println!("{}", x.0 * 100 + y.0 * 10 + z.0);
        }

        fn moved_out((x, _): (S, S)) -> S {
            x
        }

        fn main() {
            f((S(0), S(1)), (S(2), S(3)), S(4));
            println!("{}", 100);
            let _x = moved_out((S(6), S(7)));
            println!("{}", 101);
        }
        "#,
        "
        34
        5
        4
        3
        2
        0
        1
        100
        7
        101
        6
        ",
    );
}

// The bindings of a let chain are dropped when the then branch ends, the later one first.
#[test]
fn let_chain_bindings_are_dropped_in_reverse_order() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let a = Some(S(1));
            let b = Some(S(2));
            if let Some(x) = a
                && let Some(y) = b
            {
                println!("{}", 50);
            }
            println!("{}", 100);
        }
        "#,
        "
        50
        2
        1
        100
        ",
    );
}

// When a later subcondition of a chain fails, what the earlier subconditions bound is dropped before the
// `else` branch runs.
#[test]
fn let_chain_binding_is_dropped_before_else() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn main() {
            let a = Some(S(1));
            let b: Option<S> = None;
            if let Some(x) = a
                && let Some(y) = b
            {
                println!("{}", 50);
            } else {
                println!("{}", 60);
            }
            let c = Some(S(2));
            if let Some(x) = c
                && x.0 > 5
            {
                println!("{}", 70);
            } else {
                println!("{}", 80);
            }
            println!("{}", 100);
        }
        "#,
        "
        1
        60
        2
        80
        100
        ",
    );
}

// A temporary in the scrutinee of an `if let` lives through the then branch, and is dropped
// before the `else` branch runs.
#[test]
fn if_let_scrutinee_temporary_is_dropped_before_else() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn pick(s: &S) -> Option<u32> {
            if s.0 > 5 { Some(50) } else { None }
        }

        fn main() {
            if let Some(n) = pick(&S(1)) {
                println!("{}", n);
            } else {
                println!("{}", 60);
            }
            if let Some(n) = pick(&S(7)) {
                println!("{}", n);
            } else {
                println!("{}", 60);
            }
            println!("{}", 100);
        }
        "#,
        "
        1
        60
        50
        7
        100
        ",
    );
}

// What a `while let` binds is dropped at the end of each iteration, and also when a later
// subcondition of its condition ends the loop.
#[test]
fn while_let_binding_is_dropped_every_iteration() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn make(n: &mut u32, limit: u32) -> Option<S> {
            *n += 1;
            if *n < limit { Some(S(*n)) } else { None }
        }

        fn main() {
            let mut n = 0u32;
            while let Some(s) = make(&mut n, 3) {
                println!("{}", 50);
            }
            println!("{}", 100);
            let mut n = 10u32;
            while let Some(s) = make(&mut n, 20)
                && s.0 < 12
            {
                println!("{}", 60);
            }
            println!("{}", 200);
        }
        "#,
        "
        50
        1
        50
        2
        100
        60
        11
        12
        200
        ",
    );
}

// The condition of an `if` is a terminating scope: a temporary it needed is dropped before
// either branch runs, not at the end of the statement the `if` is part of.
#[test]
fn if_condition_temporary_is_dropped_before_the_branches() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn is_big(s: &S) -> bool {
            s.0 > 5
        }

        fn main() {
            if is_big(&S(7)) {
                println!("{}", 50);
            } else {
                println!("{}", 60);
            }
            let n = if is_big(&S(1)) { 70 } else { 80 };
            println!("{}", n);
            println!("{}", 100);
        }
        "#,
        "
        7
        50
        1
        80
        100
        ",
    );
}

// Each operand of `&&` and `||` is a terminating scope of its own: a temporary the left
// operand needed is dropped before the right operand runs, in a condition or anywhere else.
#[test]
fn lazy_boolean_operand_temporary_is_dropped_after_the_operand() {
    assert_output(
        r#"
        struct S(u32);

        impl Drop for S {
            fn drop(&mut self) {
                println!("{}", self.0);
            }
        }

        fn is_big(s: &S) -> bool {
            s.0 > 5
        }

        fn main() {
            if is_big(&S(6)) && (is_big(&S(7)) && is_big(&S(8))) {
                println!("{}", 50);
            }
            if (is_big(&S(1)) || is_big(&S(7))) && is_big(&S(8)) {
                println!("{}", 60);
            }
            let b = is_big(&S(6)) && is_big(&S(7));
            println!("{}", b);
            let mut n = 0u32;
            while is_big(&S(6)) && is_big(&S(7)) && n < 1 {
                n += 1;
                println!("{}", 70);
            }
            if let Some(x) = Some(81u32)
                && is_big(&S(6))
                && is_big(&S(7))
            {
                println!("{}", x);
            }
        }
        "#,
        "
        6
        7
        8
        50
        1
        7
        8
        60
        6
        7
        true
        6
        7
        70
        6
        7
        6
        7
        81
        ",
    );
}
