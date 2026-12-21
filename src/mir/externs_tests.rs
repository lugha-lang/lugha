//! Calls of C functions: lowered, borrowing their arguments, never run.

use crate::mir::test_util::{bodies, lowered};
use crate::mir::{needs_system, print};

const LIBC: &str = "extern fun strlen(s: string): c_size;\n\
                    extern \"malloc\" fun c_malloc(n: u64): CPtr;\n\
                    fun main(console: Console) {\n\
                    let s = \"a\" + \"b\";\n\
                    console.println(strlen(s));\n\
                    let p = c_malloc(8);\n\
                    let q = c_malloc(8);\n\
                    console.println(p == q);\n\
                    console.println(p != q);\n}\n";

#[test]
fn a_c_call_borrows_its_arguments_and_handles_compare_as_pointers() {
    let printed = print(&bodies(LIBC));
    for pin in [
        "= call c.strlen(_",
        "= call c.c_malloc(const 8)",
        ": CPtr",
        "= same _",
    ] {
        assert!(printed.contains(pin), "{pin} in\n{printed}");
    }
    // The string is let go of after the call, not handed to C.
    let call = printed.find("call c.strlen").expect("the call");
    assert!(printed[call..].contains("release _"), "{printed}");
}

#[test]
fn a_program_calling_c_needs_the_system() {
    assert_eq!(
        needs_system(&bodies(LIBC)).as_deref(),
        Some("a call of C's `strlen` in `main`")
    );
}

#[test]
fn out_and_mut_lend_their_places_and_ptr_is_a_value() {
    let src = "extern fun fill(out n: i64, ptr p: f64, mut b: bool, mut xs: u8[], ys: u8[]);\n\
               fun main() { let mut n = 0; let mut b = true; let mut xs: u8[] = [1];\n\
               fill(out n, ptr 2.5, mut b, mut xs, [2]); }";
    let printed = print(&bodies(src));
    assert!(
        printed.contains("call c.fill(mut _1, const 2.5, mut _2, mut _4, _5)"),
        "{printed}"
    );
}

#[test]
fn callbacks_blocking_externs_and_structs_lower_as_calls() {
    let src = "extern struct P { x: i64 }\nextern fun f(p: P): P;\n\
               extern blocking fun sleep(s: u32): u32;\n\
               extern fun sort(n: i64, cmp: direct fun(i64, i64): i32);\n\
               fun by(a: i64, b: i64): i32 = 0;\n\
               fun main() { f(P { x: 1 }); sleep(0); sort(1, by); }";
    let printed = print(&bodies(src));
    for pin in [
        "call c.f(",
        "call c.sleep(const 0)",
        "call c.sort(const 1, ",
    ] {
        assert!(printed.contains(pin), "{pin} in\n{printed}");
    }
}

#[test]
fn a_c_types_method_takes_its_handle() {
    let src = "extern type W;\nextern fun make(): W;\n\
               impl W { fun twice(self, n: i64): i64 = n * 2; }\n\
               fun main() { let w = make(); w.twice(2); }";
    let printed = print(&bodies(src));
    assert!(
        printed.contains("fun W.twice(_1: W, _2: i64): i64"),
        "{printed}"
    );
    assert!(printed.contains("call W.twice(_"), "{printed}");
}

#[test]
fn a_c_integer_field_reads_as_lughas_integer() {
    let src = "extern struct L { n: c_long }\n\
               fun main(console: Console) { let l = L { n: -1 }; console.println(l.n + 1); }";
    let printed = print(&bodies(src));
    assert!(printed.contains("L { n: const -1 }"), "{printed}");
    assert!(printed.contains("add _"), "{printed}");
}

#[test]
fn indexing_through_a_types_own_index_reads_then_hands_back() {
    let src = "struct G { cells: f64[] }\n\
               impl G {\n\
               fun index(self, at: i64): f64 = self.cells[at];\n\
               fun set_index(mut self, at: i64, v: f64) { self.cells[at] = v; }\n}\n\
               fun main() { let mut g = G { cells: [1.5] }; g[0] += 1.0; }";
    let printed = print(&lowered(src).unwrap());
    let main = &printed[printed.find("fun main").unwrap()..];
    let main = &main[..main.find("\nfun ").unwrap_or(main.len())];
    assert_eq!(main.matches("G.index").count(), 1, "{main}");
    assert_eq!(main.matches("G.set_index").count(), 1, "{main}");
}
