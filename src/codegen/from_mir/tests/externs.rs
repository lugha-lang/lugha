//! Calls of C functions, handles' equality and addresses.

use super::{compiled_for, function, ir};
use crate::codegen::Target;

const TEXT: &str = "extern fun strerror(n: i32): string;\n\
                    extern fun strlen(s: string): c_size;\n\
                    fun main(console: Console) { console.println(strlen(strerror(0))); }";

#[test]
fn a_c_call_passes_a_strings_bytes_and_copies_cs_text_back() {
    let ir = ir(TEXT);
    // Each C call runs on the C stack, through a thunk of its own.
    assert!(ir.contains("call ptr @strerror(i32"), "{ir}");
    assert!(ir.contains("call i64 @strlen(ptr"), "{ir}");
    assert!(
        function(&ir, "main").contains("@lugha_rt_str_from_c("),
        "{ir}"
    );
}

#[test]
fn a_renamed_extern_calls_its_c_symbol() {
    let src = "extern \"malloc\" fun c_malloc(n: u64): CPtr;\n\
               extern fun free(p: CPtr);\n\
               fun main() { let p = c_malloc(8); free(p); }";
    let ir = ir(src);
    assert!(ir.contains("call ptr @malloc(i64"), "{ir}");
    assert!(ir.contains("call void @free(ptr"), "{ir}");
}

#[test]
fn a_c_long_is_narrowed_where_cs_is_narrower() {
    let src = "extern fun labs(x: c_long): c_long;\n\
               fun main(console: Console) { console.println(labs(-7)); }";
    let ir = compiled_for(src, Target::Armv7Linux).expect("compiles");
    assert!(
        function(&ir, "main").contains("@lugha_rt_panic_c_int"),
        "{ir}"
    );
    let wide = super::ir(src);
    assert!(
        !function(&wide, "main").contains("@lugha_rt_panic_c_int"),
        "{wide}"
    );
}

#[test]
fn handles_compare_and_give_their_address_as_pointers() {
    let src = "extern \"malloc\" fun c_malloc(n: u64): CPtr;\n\
               interface Id { fun id(self): u64; }\n\
               derive Id for handle { fun id(self): u64 = derive.address(self); }\n\
               fun id<T: Id>(x: T): u64 = x.id();\n\
               fun main(console: Console) { let p = c_malloc(8); let q = c_malloc(8); \
               console.println(\"{p == q} {p != q} {id(p)}\"); }";
    let ir = ir(src);
    assert!(ir.contains("icmp eq ptr"), "{ir}");
    assert!(ir.contains("ptrtoint ptr"), "{ir}");
}

#[test]
fn a_handle_shows_its_type_never_its_address() {
    let src = "extern \"malloc\" fun c_malloc(n: u64): CPtr;\n\
               fun main(console: Console) { console.println(c_malloc(8).debug()); }";
    assert!(ir(src).contains("c\"<CPtr>\\00\""), "{}", ir(src));
}

#[test]
fn a_struct_crosses_by_cs_rules_for_the_target() {
    let src = "extern struct LDiv { quot: c_long, rem: c_long }\n\
               extern fun ldiv(a: c_long, b: c_long): LDiv;\n\
               fun main(console: Console) { let d = ldiv(9, 2); console.println(d.quot + d.rem); }";
    let ir = ir(src);
    assert!(ir.contains("call { i64, i64 } @ldiv(i64"), "{ir}");
    // On 32-bit ARM a result of two words or more comes back in memory.
    let arm = compiled_for(src, Target::Armv7Linux).expect("compiles");
    assert!(arm.contains("call void @ldiv(ptr sret"), "{arm}");
}

#[test]
fn out_and_mut_slots_are_stored_back_and_ptr_ones_are_not() {
    let src = "extern fun frexp(x: f64, out e: i32): f64;\n\
               extern fun modf(x: f64, mut i: f64): f64;\n\
               extern fun ldexp(ptr x: f64, e: i32): f64;\n\
               fun main(console: Console) { let mut e: i32 = 9; let mut i = 0.0; \
               console.println(frexp(8.0, out e) + modf(2.5, mut i) + ldexp(ptr 1.0, 2)); \
               console.println(\"{e} {i}\"); }";
    let main = function(&ir(src), "main").to_string();
    for slot in [
        "%out = alloca i32",
        "%mut = alloca double",
        "%ptr = alloca double",
    ] {
        assert!(main.contains(slot), "{slot} in {main}");
    }
    assert!(main.contains("store i32 0, ptr %out"), "{main}");
    assert_eq!(main.matches("%out.value").count(), 4, "{main}");
}

#[test]
fn a_mut_array_is_made_the_callers_own_before_c_writes_it() {
    let src = "extern fun fill(mut xs: u8[], n: i64);\n\
               fun main(console: Console) { let mut xs: u8[] = [0, 0]; let ys = xs; \
               fill(mut xs, 2); console.println(ys[0]); }";
    let main = function(&ir(src), "main").to_string();
    // A shared array is copied, a second allocation, before C's call.
    let call = main.find("@lugha_rt_c_call").expect("C's call");
    assert_eq!(
        main[..call].matches("@lugha_rt_rc_alloc").count(),
        2,
        "{main}"
    );
}

#[test]
fn a_blocking_call_and_a_callback_go_as_in_the_default_build() {
    let src = "extern blocking fun usleep(us: u32): i32;\n\
               extern fun each(f: direct fun(i64, data), user: data, free: release);\n\
               fun main(console: Console) { let k = 2; usleep(1); \
               each(fun(x: i64) = console.println(x * k)); }";
    let ir = ir(src);
    assert!(ir.contains("@lugha_rt_c_blocking"), "{ir}");
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_cb_pin"), "{ir}");
    assert!(ir.contains("@lugha_rt_cb_release"), "{ir}");
}
