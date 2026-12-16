//! The derive intrinsics, unrolled for each type a derive block reaches:
//! keys hashed through `derive.fold` and `derive.index`, checked against
//! what compiled lughac prints running the same program.

use crate::mir::print;
use crate::mir::test_util::{bodies, ran};

const KEYS: &str = r#"
struct Point { x: i64, y: i64 } with Key

enum Shape { Dot, Line(i64, i64), Named(string) } with Key

fun main(console: Console) {
    let mut seen: Map<Shape, i64> = Map {};
    seen[Shape.Line(1, 2)] = 1;
    seen[Shape.Line(1, 2)] = 2;
    seen[Shape.Line(2, 1)] = 3;
    seen[Shape.Dot] = 4;
    seen[Shape.Named("a")] = 5;
    console.println("{seen.len} {seen[Shape.Line(1, 2)]} {seen[Shape.Dot]} {seen.has(Shape.Named("b"))}");
    let points = Set { Point { x: 1, y: 2 }, Point { x: 2, y: 1 }, Point { x: 1, y: 2 } };
    console.println("{points.len} {points.has(Point { x: 2, y: 1 })} {points.has(Point { x: 3, y: 3 })}");
    let pairs = Set { (1, "a"), (1, "b"), (1, "a") };
    console.println("{pairs.len} {pairs.has((1, "b"))}");
}
"#;

#[test]
fn structs_tuples_and_enums_hash_as_compiled() {
    assert_eq!(ran(KEYS), ("4 2 4 false\n2 true false\n2 true\n".into(), 0));
}

#[test]
fn a_fold_calls_the_step_once_per_field_and_an_index_switches_on_the_variant() {
    let printed = print(&bodies(KEYS));
    let start = printed
        .find("fun $prelude.Key@struct.hash<Point>")
        .expect("the struct's hash is lowered");
    let hash = &printed[start..];
    let hash = &hash[..hash.find("\n\n").unwrap_or(hash.len())];
    assert_eq!(hash.matches("$prelude.$part<i64>").count(), 2, "{hash}");
    let start = printed
        .find("fun $prelude.Key@enum.hash<Shape>")
        .expect("the enum's hash is lowered");
    let hash = &printed[start..];
    let hash = &hash[..hash.find("\n\n").unwrap_or(hash.len())];
    assert!(
        hash.contains("switch variant _1 -> [Dot: bb1, Line: bb2, Named: bb3]"),
        "{hash}"
    );
    assert_eq!(hash.matches("$prelude.$part<i64>").count(), 2, "{hash}");
    assert_eq!(hash.matches("$prelude.$part<string>").count(), 1, "{hash}");
}
