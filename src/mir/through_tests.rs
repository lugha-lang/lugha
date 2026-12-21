//! Writes through the element a type's own `index` gives, each program
//! checked against what compiled lughac prints running it.

use crate::mir::print;
use crate::mir::test_util::{bodies, ran};

const GRID: &str = "struct Grid { cells: f64[] }\n\
    impl Grid {\n\
    fun index(self, at: i64): f64 = self.cells[at];\n\
    fun set_index(mut self, at: i64, v: f64) { self.cells[at] = v; }\n}\n";

const ROWS: &str = "struct P { x: i64, y: i64 }\n\
    struct Rows { rows: i64[][], ps: P[] }\n\
    impl Rows {\n\
    fun index(self, i: i64): i64[] = self.rows[i];\n\
    fun set_index(mut self, i: i64, v: i64[]) { self.rows[i] = v; }\n}\n\
    struct Ps { ps: P[] }\n\
    impl Ps {\n\
    fun index(self, i: i64): P = self.ps[i];\n\
    fun set_index(mut self, i: i64, v: P) { self.ps[i] = v; }\n}\n\
    struct Outer { inner: Rows[] }\n\
    impl Outer {\n\
    fun index(self, i: i64): Rows = self.inner[i];\n\
    fun set_index(mut self, i: i64, v: Rows) { self.inner[i] = v; }\n}\n";

#[test]
fn a_compound_assignment_reads_then_hands_back() {
    let src = format!(
        "{GRID}fun main(console: Console) {{\n\
         let mut g = Grid {{ cells: [1.5, 2.0] }};\n\
         g[0] += 1.0; g[1] *= 3.0;\n\
         console.println(\"{{g[0]}} {{g[1]}}\");\n}}\n"
    );
    assert_eq!(ran(&src), ("2.5 6.0\n".into(), 0));
    let printed = print(&bodies(&src));
    let main = &printed[printed.find("fun main").unwrap()..];
    let main = &main[..main.find("\nfun ").unwrap_or(main.len())];
    assert_eq!(main.matches("Grid.set_index").count(), 2, "{main}");
}

#[test]
fn an_operator_method_on_the_element_is_the_one_called() {
    let src = "struct V { x: i64 }\n\
               impl Add<V> for V { fun add(self, o: V): V = V { x: self.x + o.x }; }\n\
               struct Vs { vs: V[] }\n\
               impl Vs {\n\
               fun index(self, i: i64): V = self.vs[i];\n\
               fun set_index(mut self, i: i64, v: V) { self.vs[i] = v; }\n}\n\
               fun main(console: Console) {\n\
               let mut vs = Vs { vs: [V { x: 1 }] };\n\
               vs[0] += V { x: 41 };\n\
               console.println(vs[0].x);\n}\n";
    assert_eq!(ran(src), ("42\n".into(), 0));
}

#[test]
fn fields_elements_and_a_second_index_inside_write_through() {
    let src = format!(
        "{ROWS}fun main(console: Console) {{\n\
         let mut r = Rows {{ rows: [[1, 2], [3]], ps: [] }};\n\
         r[0][1] = 20;\n\
         r[1].push(4);\n\
         let mut ps = Ps {{ ps: [P {{ x: 1, y: 2 }}] }};\n\
         ps[0].x = 7;\n\
         let mut o = Outer {{ inner: [r] }};\n\
         o[0][0][1] = 8;\n\
         console.println(\"{{o[0][0].debug()}} {{o[0][1].debug()}} {{ps[0].x}} {{ps[0].y}}\");\n}}\n"
    );
    assert_eq!(ran(&src), ("[1, 8] [3, 4] 7 2\n".into(), 0));
}

#[test]
fn a_loop_over_an_element_hands_it_back_on_every_way_out() {
    let src = format!(
        "{ROWS}fun first(r: Rows): Rows {{\n\
         let mut r = r;\n\
         for x of mut r[0] {{ x += 100; return r; }}\n\
         r\n}}\n\
         fun main(console: Console) {{\n\
         let mut r = Rows {{ rows: [[1, 2], [3]], ps: [] }};\n\
         for x of mut r[1] {{ x += 10; break; }}\n\
         for x of mut r[0] {{ x *= 2; }}\n\
         let r = first(r);\n\
         console.println(\"{{r[0].debug()}} {{r[1].debug()}}\");\n}}\n"
    );
    // `return r` reads `r` before the copy is handed back, in both builds.
    assert_eq!(ran(&src), ("[2, 4] [13]\n".into(), 0));
}

#[test]
fn swap_exchanges_with_a_copy_handed_back() {
    let src = format!(
        "{GRID}fun main(console: Console) {{\n\
         let mut g = Grid {{ cells: [1.5, 2.0] }};\n\
         let mut y = 9.0;\n\
         swap(g[1], y);\n\
         console.println(\"{{g[1]}} {{y}}\");\n}}\n"
    );
    assert_eq!(ran(&src), ("9.0 2.0\n".into(), 0));
}

#[test]
fn the_index_is_evaluated_once() {
    let src = format!(
        "{GRID}fun at(console: Console, i: i64): i64 {{ console.println(\"at {{i}}\"); i }}\n\
         fun main(console: Console) {{\n\
         let mut g = Grid {{ cells: [1.5, 2.0] }};\n\
         g[at(console, 1)] -= 0.5;\n\
         console.println(g[1]);\n}}\n"
    );
    assert_eq!(ran(&src), ("at 1\n1.5\n".into(), 0));
}

#[test]
fn a_bound_and_an_interface_value_index_through_their_methods() {
    let src = "interface Table {\n\
               fun index(self, i: i64): i64;\n\
               fun set_index(mut self, i: i64, v: i64);\n}\n\
               struct Cells { xs: i64[] }\n\
               impl Table for Cells {\n\
               fun index(self, i: i64): i64 = self.xs[i];\n\
               fun set_index(mut self, i: i64, v: i64) { self.xs[i] = v; }\n}\n\
               fun bump<T: Table>(t: T, i: i64): T { let mut t = t; t[i] += 10; t }\n\
               fun main(console: Console) {\n\
               let c = bump(Cells { xs: [1, 2] }, 1);\n\
               let mut t: Table = c;\n\
               t[0] += 5;\n\
               console.println(\"{t[0]} {t[1]}\");\n}\n";
    assert_eq!(ran(src), ("6 12\n".into(), 0));
}
