//! Functions C calls by name, and the values C holds.

use super::{ir, library_ir};

const LIB: &str = "struct Tally { n: i64 }\n\
                   extern fun twice(x: c_long): c_long { x * 2 }\n\
                   extern fun open(start: i64): Held<Tally> = Held.new(Tally { n: start });\n\
                   extern fun add(h: Held<Tally>, by: i64): i64 { h.value().n + by }\n";

#[test]
fn a_library_has_a_c_entry_per_export_and_no_main() {
    let ir = library_ir(LIB);
    for entry in [
        "define i64 @twice(",
        "define i64 @open(",
        "define i64 @add(",
    ] {
        assert!(ir.contains(entry), "{entry} in {ir}");
    }
    assert!(ir.contains("@lugha_rt_export_run"), "{ir}");
    assert!(!ir.contains("define i32 @main("), "{ir}");
}

#[test]
fn a_librarys_own_functions_stay_inside() {
    let ir = library_ir(LIB);
    assert!(ir.contains("define internal i64 @lugha_fn_twice("), "{ir}");
    assert!(!ir.contains("define i64 @lugha_fn_"), "{ir}");
}

#[test]
fn a_programs_export_is_an_entry_beside_main() {
    let ir = ir("extern fun twice(x: i64): i64 { x * 2 }\nfun main() {}");
    assert!(ir.contains("define i64 @twice("), "{ir}");
    assert!(ir.contains("define i32 @main("), "{ir}");
    assert!(ir.contains("define i64 @lugha_fn_twice("), "{ir}");
}

#[test]
fn held_values_go_through_the_runtimes_table() {
    let ir = library_ir(LIB);
    assert!(ir.contains("call i64 @lugha_rt_held_put("), "{ir}");
    assert!(ir.contains("call ptr @lugha_rt_held_get("), "{ir}");
}
