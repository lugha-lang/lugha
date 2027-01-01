//! Iterator loops in codegen: `for x of e`
//! keeps a copy of `e` in a hidden slot and calls its `next` until `None`,
//! directly for a concrete type and through the table for an interface value.

#[cfg(test)]
mod tests {
    use crate::codegen::interfaces::tests::body;
    use crate::codegen::test_util::ir;

    const COUNT: &str = "struct Count { n: i64 }\n\
        impl Iter<i64> for Count { fun next(mut self): Option<i64> = None; }\n\
        interface Source<T>: Iter<T> { }\n\
        impl Source<i64> for Count { }\n";

    #[test]
    fn a_loop_over_an_interface_value_calls_through_its_table() {
        let ir = ir(&format!(
            "{COUNT}fun main(console: Console) {{ let s: Source<i64> = Count {{ n: 1 }}; for n of s {{ console.println(n); }} }}"
        ));
        let main = body(&ir, "main");
        // Through a slot loaded from the table, whatever its number.
        let next = (main.lines())
            .find(|l| l.contains("(ptr sret(%\"Option<i64>\")"))
            .expect(main);
        assert!(next.contains("call void %slot"), "{next}");
    }

    #[test]
    fn a_loop_over_an_interface_value_copies_a_shared_box_before_next() {
        let ir = ir(&format!(
            "{COUNT}fun main(console: Console) {{ let s: Source<i64> = Count {{ n: 1 }}; for n of s {{ console.println(n); }} for n of s {{ console.println(n); }} }}"
        ));
        let main = body(&ir, "main");
        // The loop's copy shares the box with `s`, which a second loop reads.
        let copy = main.find("box.copy").expect(main);
        let next = main.find("(ptr sret(%\"Option<i64>\")").expect("`next`");
        assert!(copy < next, "{main}");
    }

    #[test]
    fn of_mut_aliases_elements_and_steps_the_place() {
        let ir = ir("fun main() { let mut xs = [1, 2]; for x of mut xs { x += 1; } }");
        let main = &ir[ir.find("@lugha_fn_main(").unwrap()..];
        assert!(
            !main.contains("%x = alloca"),
            "the element is the variable: {main}"
        );
        // Each write reaches the element through `xs`, which the loop
        // owns once, before it starts.
        assert!(
            main.contains("hoist.clone") && !main.contains("cow.clone"),
            "{main}"
        );
    }
}
