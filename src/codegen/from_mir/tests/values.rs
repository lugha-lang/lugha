//! `mut`, debug forms, constants, numbers, closures and interfaces.

use super::{function, ir, shapes};

#[test]
fn a_mut_parameter_is_the_callers_place() {
    let src = "fun bump(mut n: i64) { n += 1; }\n\
               fun main(console: Console) {\n    let mut x = 1;\n    bump(mut x);\n    console.println(x);\n}";
    let ir = ir(src);
    let bump = function(&ir, "bump");
    assert!(
        bump.contains("define void @lugha_fn_bump(ptr %0)"),
        "{bump}"
    );
    assert!(bump.contains("store i64 %value, ptr %0"), "{bump}");
    assert!(
        function(&ir, "main").contains("call void @lugha_fn_bump(ptr %_"),
        "{ir}"
    );
}

#[test]
fn a_mut_argument_makes_an_array_on_its_way_the_callers_own() {
    let src = "fun add(mut items: i64[], x: i64) { items.push(x); }\n\
               fun main(console: Console) {\n    let mut rows = [[1], [2]];\n    let other = rows;\n    add(mut rows[0], 2);\n    console.println(other.len);\n}";
    let ir = ir(src);
    let main = function(&ir, "main");
    let (before, _) = (main.split_once("@lugha_fn_add(ptr %element"))
        .unwrap_or_else(|| panic!("passes the element's address: {main}"));
    assert!(before.contains("cow.clone"), "{main}");
}

#[test]
fn a_debug_form_is_built_from_the_mirs_shapes() {
    let src = "struct P { x: i64, s: string }\n\
               fun main(console: Console) { console.println(P { x: 1, s: \"a\" }.debug()); }";
    let ir = ir(src);
    assert!(ir.contains("define internal ptr @lugha_mir_debug_"), "{ir}");
    assert!(ir.contains("@lugha_rt_str_quote"), "{ir}");
}

#[test]
fn a_mut_bool_field_passes_its_address() {
    let src = "struct S { on: bool }\n\
               fun flip(mut b: bool) { b = !b; }\n\
               fun main(console: Console) { let mut s = S { on: true }; flip(mut s.on); console.println(s.on); }";
    let ir = ir(src);
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_fn_flip(ptr %field"), "{main}");
}

#[test]
fn joining_arrays_makes_a_new_array_holding_each_element() {
    let src = "fun main(console: Console) { let xs = [\"a\"] + [\"b\"]; console.println(xs[1]); }";
    let ir = ir(src);
    let main = function(&ir, "main");
    // Two arrays, the joined one, and the `Display` box printing takes.
    assert_eq!(
        main.matches("call ptr @lugha_rt_rc_alloc").count(),
        4,
        "{main}"
    );
    assert!(main.contains("joined.len"), "{main}");
}

#[test]
fn a_constant_is_a_global_filled_before_main() {
    let src = "const NAME: string = \"x\";\n\
               fun main(console: Console) { console.println(NAME); }";
    let ir = ir(src);
    let start = ir.find("define void @lugha_const_init()").expect(&ir);
    let init = &ir[start..start + ir[start..].find("\n}").expect("its end")];
    assert!(init.contains("@\"lugha_fn_$const/NAME\"()"), "{init}");
    assert!(init.contains("@lugha_rt_rc_freeze_start"), "{init}");
    assert!(
        function(&ir, "main").contains("load ptr, ptr @lugha_const_NAME"),
        "{ir}"
    );
}

#[test]
fn a_numbers_methods_use_codegens_intrinsics() {
    let src = "fun main(console: Console) {\n    let a: u8 = 250;\n    \
               console.println(\"{a.wrapping_add(9)} {a.checked_add(9).debug()} {a.saturating_mul(2)} {a.rotate_left(3)} {a.count_ones()}\");\n}";
    let ir = ir(src);
    let main = function(&ir, "main");
    for intrinsic in [
        "@llvm.uadd.with.overflow.i8",
        "@llvm.fshl.i8",
        "@llvm.ctpop.i8",
    ] {
        assert!(main.contains(intrinsic), "{intrinsic}: {main}");
    }
}

#[test]
fn a_rounding_that_doesnt_fit_panics() {
    let src = "fun main(console: Console) { let x = 300.5; console.println(x.round<u8>()); }";
    let ir = ir(src);
    assert!(ir.contains("conversion out of range"), "{ir}");
}

#[test]
fn a_named_function_as_a_value_is_its_wrapper_and_no_environment() {
    let src = "fun inc(x: i64): i64 = x + 1;\n\
               fun main(console: Console) { let f = inc; console.println(f(1)); }";
    let ir = ir(src);
    let main = function(&ir, "main");
    assert!(main.contains("store ptr @\"lugha_fn_$ref/inc\""), "{main}");
    assert!(main.contains("invoke i64 %"), "{main}");
}

#[test]
fn a_closure_holds_its_captures_in_one_object_and_capturing_nothing_holds_none() {
    let src = "fun main(console: Console) {\n    let tag = \"!\";\n    \
               let f = fun(s: string): string = s + tag;\n    let g = fun(x: i64): i64 = x;\n    \
               console.println(f(\"a\"));\n    console.println(g(1));\n}";
    let ir = ir(src);
    let main = function(&ir, "main");
    // One environment, and a `Display` box for each thing printed.
    assert_eq!(main.matches("@lugha_rt_rc_alloc(").count(), 3, "{main}");
    assert!(main.contains("@lugha_rc_drop_env."), "{main}");
}

#[test]
fn a_function_values_debug_form_is_fun() {
    let src = "fun inc(x: i64): i64 = x + 1;\n\
               fun main(console: Console) { let f = inc; console.println(f.debug()); }";
    assert!(ir(src).contains("<fun>"));
}

#[test]
fn a_conversion_boxes_the_value_with_its_table_and_a_call_goes_through_a_slot() {
    let ir = shapes(
        "let s: Shape = Sq { s: 2 }; let n: Shape = 5; console.println(s.area() + n.area());",
    );
    let table = "@lugha_vt_Sq.Shape = internal constant { ptr, ptr, ptr, ptr } { ptr @lugha_type_Sq, ptr @lugha_copy_2Sq_box";
    assert!(ir.contains(table), "{ir}");
    let main = function(&ir, "main");
    // Two `Shape` boxes, and the `Display` box printing takes.
    assert_eq!(main.matches("@lugha_rt_rc_alloc(").count(), 3, "{main}");
    // The slot after identity and copy, called with the box.
    let slot = "getelementptr inbounds nuw { ptr, ptr, ptr }";
    assert!(
        main.contains(slot) && main.contains("%slot(ptr %"),
        "{main}"
    );
    // `i64`'s `self` by value: a function loading it from the box.
    let start = ir
        .find("define internal i64 @\"lugha_mir_receive_")
        .expect(&ir);
    let receive = &ir[start..start + ir[start..].find("\n}").expect("its end")];
    assert!(receive.contains("load i64, ptr %0"), "{receive}");
}

#[test]
fn mut_self_copies_a_shared_box_first_and_a_type_pattern_compares_identities() {
    let ir = shapes(
        "let mut s: Shape = Sq { s: 2 }; s.grow(3); match s { q: Sq => console.println(q.s), _ => {} }",
    );
    let main = function(&ir, "main");
    assert!(main.contains("box.copy"), "{main}");
    assert!(
        main.contains("icmp eq ptr") && main.contains("@lugha_type_Sq"),
        "{main}"
    );
}
