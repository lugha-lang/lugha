//! Counting, unwinding, strings, arrays, boxes and boxed payloads.

use super::{function, ir};

#[test]
fn a_string_is_retained_and_released_through_the_runtime() {
    let src = "fun keep(s: string): string = s;\n\
               fun main(console: Console) { let t = keep(\"a\"); console.println(t); }";
    let main = ir(src);
    let main = function(&main, "main");
    assert!(main.contains("@lugha_rc_dec"), "{main}");
}

#[test]
fn a_struct_is_released_field_by_field_and_except_retains_first() {
    let src = "struct Pair { a: string, b: string }\n\
               fun make(n: i64): Pair = Pair { a: \"a{n}\", b: \"b{n}\" };\n\
               fun first(p: Pair): string = p.a;\n\
               fun main(console: Console) { console.println(first(make(1))); }";
    let ir = ir(src);
    // Quoted: the name has a `$`.
    let start = ir
        .find("define ptr @\"lugha_fn_first/$own\"")
        .expect("defined");
    let first = &ir[start..start + ir[start..].find("\n}").expect("its end")];
    let retain = first.find("@lugha_rc_inc").expect("the part retained");
    let release = first
        .find("@lugha_rc_release_at_4Pair")
        .expect("the pair released");
    assert!(retain < release, "{first}");
}

const DEEP: &str = "fun inner(n: i64): i64 {
    let held = \"inner {n}\";
    if n > 0 { panic(\"deep\"); }
    if held == \"\" { 0 } else { n }
}
fun outer(n: i64): i64 {
    let held = \"outer {n}\";
    let r = inner(n);
    if held == \"\" { r } else { r + 1 }
}
fun main(console: Console) { console.println(outer(1)); }";

#[test]
fn a_call_where_a_panic_may_start_unwinds_to_its_cleanup_block() {
    let ir = ir(DEEP);
    let outer = function(&ir, "outer");
    assert!(outer.contains("invoke i64 @lugha_fn_inner"), "{outer}");
    assert!(outer.contains("landingpad"), "{outer}");
    assert!(outer.contains("resume"), "{outer}");
    // Making the string can't panic: it unwinds to no cleanup, which
    // would let go of a string not held yet.
    assert!(
        outer.contains("call ptr @lugha_rt_to_string_i64"),
        "{outer}"
    );
    let inner = function(&ir, "inner");
    assert!(inner.contains("@lugha_rt_panic"), "{inner}");
}

#[test]
fn a_cleanup_blocks_own_release_is_a_plain_call() {
    let ir = ir(DEEP);
    let outer = function(&ir, "outer");
    assert!(!outer.contains("invoke void @lugha_rc"), "{outer}");
}

#[test]
fn strings_are_joined_and_made_as_codegen_does() {
    let ir =
        ir("fun main(console: Console) {\n    let n = 3;\n    console.println(\"n is {n}\");\n}");
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_to_string_i64"), "{main}");
    assert!(main.contains("@lugha_rt_str_concat"), "{main}");
}

#[test]
fn a_panic_built_at_run_time_keeps_its_place_in_its_text() {
    let src = "fun main(console: Console) {\n    let n = 3;\n    panic(\"n is {n}\");\n}";
    let main = ir(src);
    let main = function(&main, "main");
    assert!(main.contains("@lugha_rt_panic_text"), "{main}");
}

#[test]
fn an_array_literal_allocates_and_stores_each_element() {
    let ir = ir("fun main(console: Console) { let xs = [7, 8, 9]; console.println(xs[1]); }");
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_rc_alloc("), "{main}");
    assert!(main.contains("store i64 7"), "{main}");
    assert!(main.contains("store i64 9"), "{main}");
}

#[test]
fn an_index_is_bounds_checked() {
    let ir = ir("fun main(console: Console) { let xs = [7, 8]; console.println(xs[1]); }");
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_panic_bounds("), "{main}");
    assert!(main.contains("icmp ult i64"), "{main}");
}

#[test]
fn a_write_through_an_index_makes_the_array_its_own_and_a_read_does_not() {
    let read = ir("fun main(console: Console) { let xs = [7, 8]; console.println(xs[0]); }");
    assert!(!function(&read, "main").contains("cow.clone"), "{read}");
    let write = ir("fun main(console: Console) {\n\
                    let mut xs = [7, 8];\n    xs[0] = 1;\n    console.println(xs[0]);\n}");
    let main = function(&write, "main");
    let own = main.find("cow.clone").expect("the write owns the array");
    let store = main.find("store i64 1").expect("the element is stored");
    assert!(own < store, "{main}");
}

#[test]
fn push_owns_the_array_then_grows_it_when_full() {
    let ir = ir(
        "fun main(console: Console) {\n    let mut xs = [1];\n    xs.push(2);\n    console.println(xs[1]);\n}",
    );
    let main = function(&ir, "main");
    let own = main.find("cow.clone").expect("push owns the array");
    let grow = main.find("@lugha_rt_array_grow(").expect("push grows");
    assert!(own < grow, "{main}");
}

#[test]
fn a_box_is_made_and_read_with_codegens_layout() {
    let src = "fun main(console: Console) {\n    let r = Ref.new(1);\n    r.set(2);\n    console.println(r.get());\n}";
    let ir = ir(src);
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_rc_alloc("), "{main}");
    assert!(main.contains("store i64 2"), "{main}");
}

#[test]
fn a_boxed_tail_is_allocated_and_read_through() {
    let src = "enum L { Nil, Cons(i64, L) }\n\
               fun head(l: L): i64 { match l { .Nil => 0, .Cons(_, .Cons(x, _)) => x, .Cons(x, _) => x } }\n\
               fun main(console: Console) { console.println(head(L.Cons(1, L.Cons(2, L.Nil)))); }";
    let ir = ir(src);
    assert!(
        function(&ir, "main").contains("@lugha_rt_rc_alloc(i64 24,"),
        "{ir}"
    );
    assert!(function(&ir, "head").contains("load ptr"), "{ir}");
}

#[test]
fn release_except_through_a_box_checks_whether_the_box_is_shared() {
    let src = "enum L { Nil, Cons(i64, L) }\n\
               fun main(console: Console) {\n\
                   let mut l = L.Cons(1, L.Cons(2, L.Nil));\n\
                   let mut total = 0;\n\
                   let mut more = true;\n\
                   while more {\n\
                       match l {\n\
                           .Cons(x, rest) => { total += x; l = rest; }\n\
                           .Nil => { more = false; }\n\
                       }\n\
                   }\n\
                   console.println(total);\n\
               }";
    let main = ir(src);
    let main = function(&main, "main");
    assert!(main.contains("except.alone"), "{main}");
    assert!(main.contains("@lugha_rt_rc_set_drop("), "{main}");
}

#[test]
fn a_weak_reference_is_made_and_read_through_the_runtime() {
    let src = "fun main(console: Console) {\n\
               let r = Ref.new(5);\n\
               let w = Weak.new(r);\n\
               match w.get() { .Some(k) => console.println(k.get()), .None => console.println(0) }\n\
               console.println(w.debug());\n}";
    let ir = ir(src);
    let main = function(&ir, "main");
    assert!(main.contains("call ptr @lugha_rt_weak_new("), "{main}");
    assert!(main.contains("call ptr @lugha_rt_weak_get("), "{main}");
    // A box a weak reference may point at carries its cell's word.
    assert!(
        ir.contains("@lugha_rt_rc_alloc(i64 16, ptr @lugha_rc_drop_wbox_i64)"),
        "{ir}"
    );
    assert!(ir.contains(r#"c"Weak(\E2\80\A6)\00""#), "{ir}");
}

#[test]
fn a_loops_array_is_owned_before_it_and_its_writes_skip_the_test() {
    let src = "struct Grid { cells: i64[] }\n\
               fun fill(mut g: Grid) { for i in 0..g.cells.len { g.cells[i] = i; } }\n\
               fun main(console: Console) {\n\
               let mut xs = [1, 2, 3];\n\
               for i in 0..3 { xs[i] = xs[i] * 2; }\n\
               let mut g = Grid { cells: [0, 0] };\n\
               fill(mut g);\n\
               console.println(xs[2] + g.cells[1]);\n}";
    let ir = ir(src);
    for name in ["main", "fill"] {
        let body = function(&ir, name);
        assert!(body.contains("hoist.clone"), "{name}: {body}");
        // The write after the loop, in `main`, is tested; none inside is.
        let tests = body.matches("cow.clone:").count();
        assert!(tests <= usize::from(name == "main"), "{name}: {body}");
    }
}

#[test]
fn an_array_copied_in_its_loop_keeps_the_test_at_each_write() {
    let src = "fun main(console: Console) {\n\
               let mut xs = [1, 2, 3];\n\
               let mut all: i64[][] = [];\n\
               for i in 0..3 { xs[i] = 0; all.push(xs); }\n\
               console.println(all.len);\n}";
    let ir = ir(src);
    let main = function(&ir, "main");
    assert!(main.contains("cow.clone"), "{main}");
    assert!(!main.contains("hoist.clone"), "{main}");
}
