//! Owning arrays once per loop.
//!
//! Copy-on-write (`codegen::cow`) tests the shared flag of every array on a
//! write's path. Before a loop, `hoist_loop` makes unique the arrays the
//! loop writes through, when nothing in the loop can share them again;
//! writes inside the loop then skip the test
//! (`codegen::places::own_place`).
//!
//! "Can't share" is syntactic and per root variable. The root may appear
//! only as the root of a written place whose new value holds no array, or
//! in a read whose value holds no array. Every array under such a root is
//! then marked by nothing in the loop and cloned by nothing (a clone needs
//! a shared array), so once unique before the loop, it stays unique.

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    /// `main`'s body.
    fn main(src: &str) -> String {
        let ir = ir(src);
        let main = &ir[ir.find("define void @lugha_fn_main").expect("main")..];
        main[..main.find("\n}").expect("main ends")].to_owned()
    }

    /// Hoisted: owned before the loop, no test inside it.
    fn hoists(body: &str) {
        let main = main(body);
        assert!(
            main.contains("hoist.clone"),
            "owned before the loop: {main}"
        );
        assert!(!main.contains("cow.clone"), "no test in the loop: {main}");
    }

    /// Not hoisted: every write tests the flag.
    fn keeps(body: &str) {
        let main = main(body);
        assert!(main.contains("cow.clone"), "the test stays: {main}");
    }

    #[test]
    fn a_counting_loop_owns_its_array_once() {
        hoists(
            "fun main(console: Console) { let mut counts = [0; 4]; let keep = counts; let t = [1, 2, 1];
             for i in 0..t.len { counts[t[i]] += 1; } console.println(counts[1] + keep[1]); }",
        );
    }

    #[test]
    fn nested_loops_own_each_fixed_path() {
        let src = "fun main(console: Console) { let n = 2; let mut out = [[0; 2]; 2]; let keep = out;
             for i in 0..n { for j in 0..n { out[i][j] += i * j; } } console.println(out[1][1] + keep[0][0]); }";
        hoists(src);
        // The `i` loop owns `out`; the `j` loop owns `out` and `out[i]`.
        let labels = main(src);
        let hoisted = labels
            .lines()
            .filter(|l| l.starts_with("hoist.clone"))
            .count();
        assert_eq!(hoisted, 3, "{labels}");
    }

    #[test]
    fn every_kind_of_loop_hoists() {
        hoists(
            "fun main() { let mut xs = [0; 3]; let mut k = 0; while k < 3 { xs[0] += k; k += 1; } }",
        );
        hoists("fun main() { let mut xs = [0; 3]; for x of [1, 2] { xs[1] = x; } }");
        hoists(
            "fun main(console: Console) { let mut xs = [0; 3]; for x of mut xs { x += 1; } console.println(xs[0]); }",
        );
        hoists(
            "fun main() { let mut xs = [0; 3]; let mut o = Some(1);
             while let .Some(n) = o { xs[2] = n; o = None; } }",
        );
    }

    #[test]
    fn reads_without_arrays_dont_block() {
        hoists(
            "struct P { x: i64 }
             fun main() { let mut xs = [3, 1, 2]; let p = P { x: 1 }; let mut m = 0;
             for i in 0..xs.len { if xs[i] > m { m = xs[i]; } xs[i] = m + p.x + xs.len; } }",
        );
    }

    #[test]
    fn copies_and_calls_keep_the_test() {
        let pre = "struct S { v: i64[] }
             impl S { fun first(self): i64 = self.v[0]; }
             fun id(xs: i64[]): i64[] = xs;
             fun main() { let mut xs = [1, 2]; let mut ys = [3, 4]; let mut g = [[1], [2]];
             let mut s = S { v: [1] }; let mut t = 0;";
        for body in [
            "let c = xs; xs[0] = 1;",
            "let c = id(xs); xs[0] = 1;",
            "t += s.first(); s.v[0] = 1;",
            "let f = fun(): i64 = xs[0]; xs[0] = f();",
            "swap(xs, ys); xs[0] = 1;",
            "xs = ys; xs[0] = 1;",
            "g[0] = xs; g[0][0] = 1;",
            "let row = g[1]; g[0][0] = row[0];",
            "for y of xs { t += y; } xs[0] = 1;",
            "for r of mut g { let c = r; r[0] = 1; }",
        ] {
            keeps(&format!("{pre} for i in 0..2 {{ {body} }} }}"));
        }
    }

    #[test]
    fn changing_indexes_are_not_fixed() {
        let pre = "fun two(): i64 = 1;
             fun main() { let mut g = [[1, 2], [3, 4]]; let mut k = 0;";
        for body in [
            "g[k][0] = 1; k = 1;",
            "let k = i; g[k][0] = 1;",
            "g[two()][0] = 1;",
        ] {
            // `g` itself is hoisted; `g[k]` keeps its test.
            let main = main(&format!("{pre} for i in 0..2 {{ {body} }} }}"));
            assert!(
                main.contains("hoist.clone") && main.contains("cow.clone"),
                "{main}"
            );
        }
    }
}
