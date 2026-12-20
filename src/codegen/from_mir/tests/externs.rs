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
