//! Scope settings and shields in the interpreter, where no sleeping is
//! needed: the programs that sleep are in `tests/mir.rs`, with `std.task`.

use crate::mir::print;
use crate::mir::test_util::{bodies, ran};

#[test]
fn a_limit_under_one_panics_as_the_scope_starts() {
    let src = "fun main(console: Console) {\n\
            let n = 0;\n\
            let r = scope s limit n { 1 };\n\
            console.println(r.is_ok());\n\
        }\n";
    assert_eq!(ran(src), (String::new(), 101));
}

#[test]
fn settings_and_shields_print_as_runtime_calls() {
    let src = "fun main(console: Console) {\n\
            let r = scope s limit 2 within 50 pinned { s.remaining() };\n\
            let n = shield within 5 { 1 };\n\
            console.println(n);\n\
            console.println(r.is_ok());\n\
        }\n";
    let printed = print(&bodies(src));
    for pin in [
        "rt.scope_enter<s limit within pinned>(const 2, const 50)",
        "rt.remaining(",
        "rt.shield_enter(const 5)",
        "rt.shield_exit()",
        "rt.shield_caught()",
        // `n` has a value, which a cut-off would lose.
        "rt.shield_lost()",
        "rt.shield_end()",
    ] {
        assert!(printed.contains(pin), "{pin:?} in\n{printed}");
    }
}
