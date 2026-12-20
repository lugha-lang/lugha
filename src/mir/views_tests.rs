//! Views of C's memory, C's NULL and unions: lowered, never run.

use crate::mir::test_util::bodies;
use crate::mir::{needs_system, print};

const VIEWS: &str = "extern \"malloc\" fun c_malloc(n: u64): CPtr;\n\
                     fun main(console: Console) {\n\
                     let p = c_malloc(32);\n\
                     let n = p.view(4, fun(v: MutView<i64>): i64 {\n\
                     v[0] = 1; v[1] += 2; v.copy_from([1, 2]);\n\
                     v.slice(0, 2).to_array().len + v.len });\n\
                     console.println(n);\n\
                     console.println(CPtr.null == p);\n}\n";

#[test]
fn a_view_is_made_then_handed_to_its_function() {
    let printed = print(&bodies(VIEWS));
    let view = printed.find("= view _").expect("a view");
    assert!(printed[view..].contains("= call _"), "{printed}");
    assert!(printed.contains(": MutView<i64>"), "{printed}");
}

#[test]
fn a_views_elements_and_length_lower_as_an_arrays() {
    let printed = print(&bodies(VIEWS));
    for pin in ["[_3] = const 1", "= add _2[_4], const 2", "= len _2"] {
        assert!(printed.contains(pin), "{pin} in\n{printed}");
    }
}

#[test]
fn a_views_methods_lower_to_their_rvalues() {
    let printed = print(&bodies(VIEWS));
    for pin in [
        "= copy_from _2, _5",
        "= slice _2, const 0, const 2",
        "= view_array _7",
    ] {
        assert!(printed.contains(pin), "{pin} in\n{printed}");
    }
}

#[test]
fn cptr_null_is_a_constant() {
    assert!(print(&bodies(VIEWS)).contains("same const null"));
}

#[test]
fn a_union_literal_holds_its_one_field() {
    let src = "extern union U { a: i32, b: f64 }\n\
               fun main(console: Console) { let u = U { b: 2.5 }; console.println(u.b); }";
    let printed = print(&bodies(src));
    assert!(printed.contains("= U { b: const 2.5 }"), "{printed}");
}

#[test]
fn c_memory_and_unions_need_the_system() {
    let src = "extern union U { a: i32, b: f64 }\n\
               fun main(console: Console) { let u = U { a: 1 }; console.println(u.a); }";
    assert_eq!(
        needs_system(&bodies(src)).as_deref(),
        Some("an `extern union` in `main`")
    );
    let held = "fun f(p: CPtr): i64 = p.view(1, fun(v: View<i64>) = v[0]);\n\
                fun main() { f(CPtr.null); }";
    assert_eq!(
        needs_system(&bodies(held)).as_deref(),
        Some("C's memory or pointers in `f`")
    );
}

#[test]
fn a_call_of_c_is_named_before_cs_memory() {
    assert_eq!(
        needs_system(&bodies(VIEWS)).as_deref(),
        Some("a call of C's `c_malloc` in `main`")
    );
}
