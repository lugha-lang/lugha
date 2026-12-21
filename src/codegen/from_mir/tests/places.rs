//! The places the MIR's own panics name: an operator's, an index's `[`, a
//! negation's, a repeat's and a method's, each a line and column in the
//! call to the runtime's panic; and a place written through a type's own
//! `index`, read once and handed back once.

use super::{function, ir};

/// The calls in `main` that may panic naming the place `line`, `col`.
fn panics_at(main: &str, line: u32, col: u32) -> Vec<&str> {
    let place = format!("ptr @file, i64 {line}, i64 {col})");
    main.lines().filter(|l| l.contains(&place)).collect()
}

#[test]
fn an_index_and_an_operator_name_their_places() {
    let ir = ir(
        "fun main(): i32 {\n    let xs: i32[] = [1, 2, 3];\n    let i: i32 = 1;\n    xs[i] + 1\n}",
    );
    let main = function(&ir, "main");
    assert!(
        panics_at(main, 4, 7)
            .iter()
            .any(|l| l.contains("@lugha_rt_panic_bounds(")),
        "the `[` at 4:7 in {main}"
    );
    assert!(
        !panics_at(main, 4, 11).is_empty(),
        "the `+` at 4:11 in {main}"
    );
    assert!(
        panics_at(main, 1, 1).is_empty(),
        "no panic at 1:1 in {main}"
    );
}

#[test]
fn a_narrow_signed_index_is_widened_by_its_sign() {
    let ir = ir("fun main(): i32 {\n    let xs: i32[] = [1];\n    let i: i32 = -1;\n    xs[i]\n}");
    let main = function(&ir, "main");
    assert!(main.contains("sext i32"), "{main}");
    assert!(!main.contains("zext i32"), "{main}");
}

#[test]
fn a_negation_a_repeat_a_conversion_and_a_slice_name_their_places() {
    let ir = ir(concat!(
        "fun main(console: Console) {\n",
        "    let n: i64 = 3;\n",
        "    console.println(-n);\n",
        "    console.println([0; n].len);\n",
        "    console.println(1.0e300.round<i64>());\n",
        "    console.println(\"hello\".slice(1, n));\n",
        "}",
    ));
    let main = function(&ir, "main");
    for (line, col, what) in [
        (3, 21, "the negation"),
        (4, 21, "the repeat"),
        (5, 29, "`round`"),
        (6, 29, "`slice`"),
    ] {
        assert!(
            !panics_at(main, line, col).is_empty(),
            "{what} at {line}:{col} in {main}"
        );
    }
    assert!(
        panics_at(main, 1, 1).is_empty(),
        "no panic at 1:1 in {main}"
    );
}

#[test]
fn a_write_through_index_reads_once_and_hands_back_once() {
    let ir = ir(concat!(
        "struct Grid { cells: f64[] }\n",
        "impl Grid {\n",
        "    fun index(self, at: i64): f64 = self.cells[at];\n",
        "    fun set_index(mut self, at: i64, v: f64) { self.cells[at] = v; }\n",
        "}\n",
        "fun main() { let mut g = Grid { cells: [1.5] }; g[0] += 1.0; }",
    ));
    let main = function(&ir, "main");
    let calls = |name: &str| {
        main.lines()
            .filter(|l| l.contains(&format!("@\"lugha_fn_{name}\"(")))
            .count()
    };
    assert_eq!(calls("Grid/index"), 1, "{main}");
    assert_eq!(calls("Grid/set_index"), 1, "{main}");
}
