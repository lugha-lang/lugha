//! Writing through an element a type's `index` gives (`g[i].x = v`,
//! `g[i] += v`, `g[i].push(x)`): the place's indexes are evaluated once,
//! into hidden locals; the element is read with `index` into another; the
//! write happens on that copy; then `set_index` (the call the checker
//! recorded at the `[ ]`'s `write_id`) takes the copy back. A `[ ]` further
//! in is handled the same way, by `set_index`'s own `mut self` receiver.

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn a_write_inside_an_element_reads_it_then_hands_it_back() {
        let ir = ir("struct B { xs: i64[][] }\nimpl B {\n\
            fun index(self, i: i64): i64[] = self.xs[i];\n\
            fun set_index(mut self, i: i64, v: i64[]) { self.xs[i] = v; }\n}\n\
            fun main() { let mut b = B { xs: [[1]] }; b[0][0] += 2; b[0].push(3); }");
        let main = &ir[ir.find("define void @lugha_fn_main").unwrap()..];
        let calls = |name: &str| {
            main.lines()
                .filter(|l| l.contains(" call ") && l.contains(name))
                .count()
        };
        assert_eq!(calls("B.index"), 2, "{ir}");
        assert_eq!(calls("B.set_index"), 2, "{ir}");
    }

    #[test]
    fn a_write_inside_a_map_entry_finds_its_slot() {
        let ir = ir(
            "fun main() { let mut m = Map { \"a\": [1] }; m[\"a\"].push(2); m[\"a\"][0] += 1; }",
        );
        let main = &ir[ir.find("define void @lugha_fn_main").unwrap()..];
        let main = &main[..main.find("\n}\n").unwrap()];
        let calls = |name: &str| {
            main.lines()
                .filter(|l| l.contains(" call ") && l.contains(name))
                .count()
        };
        assert_eq!(calls("$slot"), 2, "{main}");
        assert_eq!(calls("insert"), 0, "{main}");
    }
}
