//! `lughac build --emit=mir`: the experimental mid-level IR, printed.

#[path = "common/cli.rs"]
mod cli;

use cli::{ARITH, TempDir, lughac, text};

#[test]
fn a_program_it_lowers_prints_as_blocks() {
    let dir = TempDir::with(&[("arith.la", ARITH.as_bytes())]);
    let out = lughac(&dir.0, &["build", "--emit=mir", "arith.la"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "fun main(): i32\n  let _1: i32\n  let _2: i32\nbb0: _1 = mul const 3, const 4; _2 = add const 2, _1; _0 = _2; return\n"
    );
    assert_eq!(dir.entries(), ["arith.la"]);
}

#[test]
fn a_construct_it_cant_lower_yet_is_named_with_its_place() {
    let src = "struct P { x: i64 }\nimpl Debug for P { fun debug(self): string = \"p\"; }\nfun main() {\n    let s = Ref.new(P { x: 1 }).debug();\n}\n";
    let dir = TempDir::with(&[("p.la", src.as_bytes())]);
    let out = lughac(&dir.0, &["build", "--emit=mir", "p.la"]);
    assert_eq!(out.status.code(), Some(2));
    let err = text(&out.stderr);
    assert!(
        err.contains("unsupported in MIR: a hand-written `impl Debug`"),
        "{err}"
    );
    assert!(err.contains("p.la:4:13"), "{err}");
    assert!(out.stdout.is_empty());
}

#[test]
fn a_program_taking_a_capability_prints_its_system_calls() {
    let src =
        "fun main(console: Console, clock: Clock) {\n    console.println(clock.now_ms());\n}\n";
    let dir = TempDir::with(&[("c.la", src.as_bytes())]);
    let out = lughac(&dir.0, &["build", "--emit=mir", "c.la"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let printed = text(&out.stdout);
    assert!(
        printed.contains("fun main(_1: $prelude.Console, _2: $prelude.Clock)"),
        "{printed}"
    );
    assert!(printed.contains("call os.wall_ms()"), "{printed}");
}
