//! Tests of `mir::interp`: programs lowered, then run.

use crate::mir::test_util::ran;

fn prints(src: &str) -> String {
    let (out, code) = ran(src);
    assert_eq!(code, 0, "{src}");
    out
}

#[test]
fn a_loop_sums() {
    let src = "fun sum_to(n: i64): i64 { let mut i = 0; let mut s = 0; \
               while i < n { s += i; i += 1; } s }\n\
               fun main(console: Console) { console.println(sum_to(10)); }";
    assert_eq!(prints(src), "45\n");
}

#[test]
fn recursion_returns_through_frames() {
    let src = "fun fib(n: i64): i64 = if n < 2 { n } else { fib(n - 1) + fib(n - 2) };\n\
               fun main(console: Console) { console.println(fib(15)); }";
    assert_eq!(prints(src), "610\n");
}

#[test]
fn break_gives_a_loop_its_value() {
    let src = "fun main(console: Console) { let mut i = 0; \
               let x = loop { i += 3; if i > 10 { break i * 2; } }; console.println(x); }";
    assert_eq!(prints(src), "24\n");
}

#[test]
fn a_labelled_continue_goes_to_the_outer_loop() {
    let src = "fun main(console: Console) { let mut i = 0; let mut n = 0; \
               outer: while i < 3 { i += 1; let mut j = 0; \
               while true { j += 1; if j > 2 { continue outer; } n += 1; } } \
               console.println(n); }";
    assert_eq!(prints(src), "6\n");
}

#[test]
fn and_skips_its_right_side() {
    let src = "fun loud(console: Console): bool { console.println(\"called\"); true }\n\
               fun main(console: Console) { \
               console.println(false && loud(console)); \
               console.println(true && loud(console)); \
               console.println(true || loud(console)); }";
    assert_eq!(prints(src), "false\ncalled\ntrue\ntrue\n");
}

#[test]
fn overflow_at_a_narrow_width_panics() {
    let src = "fun main(console: Console) { let mut x: i8 = 120; \
               while true { x += 1; console.println(x); } }";
    let (out, code) = ran(src);
    assert_eq!(out, "121\n122\n123\n124\n125\n126\n127\n");
    assert_eq!(code, 101);
}

#[test]
fn division_by_zero_and_min_over_minus_one_panic() {
    let zero = "fun d(a: i64, b: i64): i64 = a / b;\n\
                fun main(console: Console) { console.println(d(1, 0)); }";
    assert_eq!(ran(zero), (String::new(), 101));
    let min = "fun r(a: i32, b: i32): i32 = a % b;\n\
               fun main(console: Console) { console.println(r(-2147483648, -1)); }";
    assert_eq!(ran(min), (String::new(), 101));
}

#[test]
fn print_shows_each_kind_and_main_returns_the_exit_code() {
    let src = "fun main(console: Console): i32 { let b: u8 = 255; \
               console.print(b); console.print(\" \"); console.print(-5); \
               console.println(true); 3 }";
    assert_eq!(ran(src), ("255 -5true\n".to_string(), 3));
}

#[test]
fn endless_recursion_overflows_the_stack() {
    let src = "fun down(n: i64): i64 = down(n + 1) + 1;\n\
               fun main(console: Console) { console.println(down(0)); }";
    assert_eq!(ran(src), (String::new(), 101));
}

#[test]
fn a_range_counts_up_to_its_end() {
    let src = "fun main(console: Console) { let mut s = 0; \
               for i in 0..5 { s += i; } console.println(s); }";
    assert_eq!(prints(src), "10\n");
}

#[test]
fn an_inclusive_range_stops_at_the_types_maximum() {
    let src = "fun main(console: Console) { let mut n = 0; let top: u8 = 255; \
               for b in 0..=top { n += 1; console.print(b); console.print(\" \"); } \
               console.println(n); }";
    let out = prints(src);
    assert!(out.starts_with("0 1 2 "), "{out}");
    assert!(out.ends_with("254 255 256\n"), "{out}");
}

#[test]
fn an_empty_range_never_runs_its_body() {
    let src = "fun main(console: Console) { for i in 5..2 { console.println(i); } \
               console.println(\"done\"); }";
    assert_eq!(prints(src), "done\n");
}

#[test]
fn continue_and_break_in_a_range_and_a_labelled_continue_from_inside() {
    let src = "fun main(console: Console) { \
               for i in 0..10 { if i % 2 == 0 { continue; } if i > 6 { break; } console.print(i); } \
               console.println(\"\"); \
               outer: for i in 0..3 { let mut j = 0; \
               while true { j += 1; if j > i { continue outer; } console.print(j); } } \
               console.println(\"\"); }";
    assert_eq!(prints(src), "135\n112\n");
}

#[test]
fn a_ranges_end_is_evaluated_once() {
    let src = "fun three(console: Console): i64 { console.println(\"end\"); 3 }\n\
               fun main(console: Console) { for i in 0..three(console) { console.println(i); } }";
    assert_eq!(prints(src), "end\n0\n1\n2\n");
}

#[test]
fn widening_casts_keep_values() {
    let src = "fun main(console: Console) { let a: i8 = -100; let b: u8 = 200; \
               let c: u32 = 4000000000; \
               console.println(a as i64); console.println(b as u16); console.println(c as i64); \
               console.println(b as i32 * 300); }";
    assert_eq!(prints(src), "-100\n200\n4000000000\n60000\n");
}

#[test]
fn struct_literals_fields_and_update() {
    let src = "struct P { x: i64, y: i64 }\n\
               fun main(console: Console) { let a = P { y: 2, x: 1 }; let b = P { x: 7, ..a }; \
               console.println(a.x); console.println(a.y); console.println(b.x); console.println(b.y); }";
    assert_eq!(prints(src), "1\n2\n7\n2\n");
}

#[test]
fn writing_through_fields_and_elements() {
    let src = "struct P { x: i64 }\n\
               fun main(console: Console) { let mut ps = [P { x: 1 }, P { x: 2 }]; \
               ps[1].x += 10; let mut q = ps[0]; q.x = 5; \
               console.println(ps[0].x); console.println(ps[1].x); console.println(q.x); }";
    assert_eq!(prints(src), "1\n12\n5\n");
}

#[test]
fn a_copy_changed_leaves_the_original() {
    let src = "fun main(console: Console) { let a = [1, 2, 3]; let mut b = a; b[0] = 9; \
               console.println(a[0]); console.println(b[0]); console.println(b.len); }";
    assert_eq!(prints(src), "1\n9\n3\n");
}

#[test]
fn tuples_build_and_destructure() {
    let src = "fun main(console: Console) { let t = (3, true); let (n, b) = t; \
               console.println(t.0); console.println(n); console.println(b); }";
    assert_eq!(prints(src), "3\n3\ntrue\n");
}

#[test]
fn match_takes_payloads_guards_alternatives_and_ranges() {
    let src = "enum S { Dot, Line(i64), Box(i64, i64) }\n\
               fun size(s: S): i64 = match s { .Dot => 0, .Line(n) if n > 10 => 100, \
               .Line(n) => n, .Box(w, h) => w * h };\n\
               fun kind(n: i64): i64 = match n { 0 | 1 => 1, 2..=9 => 2, _ => 3 };\n\
               fun main(console: Console) { console.println(size(S.Dot)); console.println(size(S.Line(4))); \
               console.println(size(S.Line(40))); console.println(size(S.Box(2, 3))); \
               console.println(kind(1)); console.println(kind(5)); console.println(kind(50)); }";
    assert_eq!(prints(src), "0\n4\n100\n6\n1\n2\n3\n");
}

#[test]
fn nested_variants_and_options() {
    let src = "enum T { Leaf(i64), Pair(Option<i64>, i64) }\n\
               fun f(t: T): i64 = match t { .Leaf(n) => n, .Pair(.Some(a), b) => a + b, .Pair(.None, b) => b };\n\
               fun main(console: Console) { console.println(f(T.Leaf(1))); \
               console.println(f(T.Pair(Some(2), 3))); console.println(f(T.Pair(None, 4))); }";
    assert_eq!(prints(src), "1\n5\n4\n");
}

#[test]
fn a_recursive_enum_sums_by_recursion() {
    let src = "enum List { Nil, Cons(i64, List) }\n\
               fun sum(l: List): i64 = match l { .Nil => 0, .Cons(h, t) => h + sum(t) };\n\
               fun main(console: Console) { let mut l = List.Nil; \
               for i in 1..=4 { l = List.Cons(i, l); } console.println(sum(l)); }";
    assert_eq!(prints(src), "10\n");
}

#[test]
fn if_let_while_let_and_let_else() {
    let src = "fun first(xs: i64[]): Option<i64> = if xs.len > 0 { Some(xs[0]) } else { None };\n\
               fun main(console: Console) { \
               if let .Some(n) = first([4, 5]) { console.println(n); } \
               if let .Some(n) = first([]) { console.println(n); } else { console.println(\"none\"); } \
               let mut k = 3; while let .Some(m) = if k > 0 { Some(k) } else { None } { console.print(m); k -= 1; } \
               console.println(\"\"); \
               let .Some(z) = first([]) else { console.println(\"else\"); return; }; console.println(z); }";
    assert_eq!(prints(src), "4\nnone\n321\nelse\n");
}

#[test]
fn for_of_visits_each_element() {
    let src = "fun main(console: Console) { let mut s = 0; \
               for x of [1, 2, 3] { if x == 2 { continue; } s += x; } console.println(s); }";
    assert_eq!(prints(src), "4\n");
}

#[test]
fn out_of_bounds_and_a_negative_repeat_panic() {
    let index =
        "fun main(console: Console) { let xs = [1, 2]; let i = 2; console.println(xs[i]); }";
    assert_eq!(ran(index), (String::new(), 101));
    let repeat =
        "fun main(console: Console) { let n = 0 - 1; let xs = [0; n]; console.println(xs.len); }";
    assert_eq!(ran(repeat), (String::new(), 101));
}

#[test]
fn a_long_list_is_built_and_let_go_of_without_recursing() {
    // Copies share the list and letting go walks it, so neither the time
    // nor the test thread's stack grows with its length.
    let src = "enum List { Nil, Cons(i64, List) }\n\
               fun main(console: Console) { let mut l = List.Nil; \
               for i in 0..300000 { l = List.Cons(i, l); } console.println(\"built\"); }";
    assert_eq!(prints(src), "built\n");
}

#[test]
fn strings_join_measure_index_and_compare() {
    let src = "fun main(console: Console) { let mut s = \"ab\" + \"c\"; s += \"d\"; \
               console.println(s); console.println(s.len); console.println(s[1]); \
               console.println(\"ab\" < \"abc\"); console.println(\"b\" > \"abc\"); \
               console.println(s == \"abcd\"); console.println(s != \"abcd\"); }";
    assert_eq!(prints(src), "abcd\n4\n98\ntrue\ntrue\ntrue\nfalse\n");
    let past = "fun main(console: Console) { let s = \"ab\"; let i = 2; console.println(s[i]); }";
    assert_eq!(ran(past), (String::new(), 101));
}

#[test]
fn interpolation_joins_numbers_bools_floats_and_strings() {
    let src = "fun main(console: Console) { let n = 3; let x = 1.5; let s = \"hi\"; \
               console.println(\"{s}: {n} {x} {n > 2} {{}}\"); console.println(\"\"); }";
    assert_eq!(prints(src), "hi: 3 1.5 true {}\n\n");
}

#[test]
fn floats_follow_ieee_and_print_as_compiled() {
    let src = "fun main(console: Console) { let z = 0.0; let nan = z / z; \
               console.println(1.0 / z); console.println(-1.0 / z); console.println(nan); \
               console.println(nan != nan); console.println(nan < 1.0); \
               console.println(0.1 + 0.2); console.println(7.5 % 2.0); console.println(-z); \
               console.println(1.0e16); console.println(0.00001); console.println(2.5e-7); \
               let f: f32 = 0.1; console.println(f); console.println(f * 3.0); }";
    assert_eq!(
        prints(src),
        "inf\n-inf\nNaN\ntrue\nfalse\n0.30000000000000004\n1.5\n-0.0\n1.0e16\n0.00001\n2.5e-7\n0.1\n0.3\n"
    );
}

#[test]
fn strings_and_floats_live_in_data_and_patterns() {
    let src = "struct Item { name: string, price: f64 }\n\
               fun label(i: Item): string = match i.name { \"tea\" => \"hot\", _ => \"cold\" };\n\
               fun main(console: Console) { \
               let items = [Item { name: \"tea\", price: 2.5 }, Item { name: \"juice\", price: 1.25 }]; \
               let mut total = 0.0; let mut names = \"\"; \
               for i of items { total += i.price; names += i.name; } \
               console.println(\"{names} {names.len} {total} {label(items[1])}\"); \
               console.println(\"ab\" < \"abc\"); }";
    assert_eq!(prints(src), "teajuice 8 3.75 cold\ntrue\n");
}
