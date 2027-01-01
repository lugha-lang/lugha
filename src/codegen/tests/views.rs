//! Views of C's memory, C's NULL and unions.

use super::{compiled_for, function, ir};
use crate::codegen::Target;

const VIEW: &str = "fun f(p: CPtr): i64 = p.view(2, fun(v: View<c_long>) = v[1]);\n\
                    fun main(console: Console) { console.println(f(CPtr.null)); }";

/// The closure `f` hands its view to.
fn closure(ir: &str) -> &str {
    let start = ir
        .find("define i64 @lugha_closure_f.0(")
        .expect("the closure");
    let end = start + ir[start..].find("\n}").expect("its end");
    &ir[start..end]
}

#[test]
fn a_views_element_is_bounds_checked_against_its_count() {
    let ir = ir(VIEW);
    let body = closure(&ir);
    assert!(body.contains("%in_bounds = icmp ult i64 %index"), "{body}");
    assert!(body.contains("@lugha_rt_panic_bounds"), "{body}");
}

#[test]
fn making_a_view_checks_its_pointers_alignment() {
    let ir = ir(VIEW);
    assert!(
        ir.contains("a CPtr not aligned for the view's elements"),
        "{ir}"
    );
    let f = function(&ir, "f");
    assert!(f.contains("ptrtoint") && f.contains("urem"), "{f}");
}

#[test]
fn a_view_of_c_longs_reads_cs_width_and_widens() {
    let narrow = compiled_for(VIEW, Target::Armv7Linux).expect("compiles");
    let body = closure(&narrow);
    assert!(body.contains("load i32, ptr %element"), "{body}");
    assert!(body.contains("sext i32 %elem to i64"), "{body}");
    let wide = ir(VIEW);
    assert!(closure(&wide).contains("load i64, ptr %element"), "{wide}");
}

#[test]
fn cptr_null_is_a_null_pointer() {
    let ir = ir(VIEW);
    assert!(
        function(&ir, "main").contains("@lugha_fn_f(ptr null)"),
        "{ir}"
    );
}

#[test]
fn a_unions_field_is_read_at_its_start_and_shows_as_union() {
    let src = "extern union U { a: i32, b: f64 }\n\
               fun main(console: Console) { let u = U { b: 2.5 }; \
               console.println(\"{u.a} {u.debug()}\"); }";
    let ir = ir(src);
    assert!(
        function(&ir, "main").contains("load i32, ptr %union"),
        "{ir}"
    );
    assert!(ir.contains("c\"<union>"), "{ir}");
}
