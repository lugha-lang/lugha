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
fn the_rest_of_c_is_unsupported_at_its_call() {
    let cases = [
        (
            "extern blocking fun sleep(s: u32): u32;\nfun main() { sleep(0); }",
            "sleep(0)",
            "a C function run on a helper thread (`blocking`)",
        ),
        (
            "extern fun sort(n: i64, cmp: direct fun(i64, i64): i32);\n\
             fun by(a: i64, b: i64): i32 = 0;\nfun main() { sort(1, by); }",
            "sort(1, by)",
            "a C function taking callbacks, pointers or arrays",
        ),
        (
            "extern struct P { x: i64 }\nextern fun f(p: P);\n\
             fun main() { f(P { x: 1 }); }",
            "f(P { x: 1 })",
            "a C function taking or giving a struct",
        ),
    ];
    for (src, at, what) in cases {
        let e = lowered(src).unwrap_err();
        assert_eq!(
            (&src[e.span.start..e.span.end], e.what.as_str()),
            (at, what)
        );
    }
}
