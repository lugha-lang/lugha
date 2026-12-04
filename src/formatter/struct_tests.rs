//! Field shorthand and struct patterns: printed as written, `x: x` kept.

use super::format;

fn check(src: &str, want: &str) {
    let out = format(src).unwrap_or_else(|e| panic!("{src:?}: {e}"));
    assert_eq!(out, want);
    let again = format(want).unwrap_or_else(|e| panic!("{want:?}: {e}"));
    assert_eq!(again, want, "not idempotent");
}

#[test]
fn shorthand_fields_stay_short_and_long_ones_long() {
    let src = "fun f(x: i64, y: i64): P {\n    let a = P { x, y: y };\n    P { x, ..a }\n}\n";
    check(src, src);
    check(
        "fun f(x: i64): P { P {x,y:1} }\n",
        "fun f(x: i64): P {\n    P { x, y: 1 }\n}\n",
    );
}

#[test]
fn struct_patterns_are_spaced_like_literals() {
    check(
        "fun f(p: P): i64 {\n    match p {\n        P{x:0,..}=>1,\n        geo.P {x, mut y} => x,\n        Q<i64>{ .. } => 2,\n    }\n}\n",
        "fun f(p: P): i64 {\n    match p {\n        P { x: 0, .. } => 1,\n        geo.P { x, mut y } => x,\n        Q<i64> { .. } => 2,\n    }\n}\n",
    );
    let src = "fun f(ps: P[]) {\n    for P { x, .. } of ps {\n        let P { y: (a, _), .. } = x;\n    }\n}\n";
    check(src, src);
}
