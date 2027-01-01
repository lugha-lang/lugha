//! `swap(a, b)`: both places are evaluated left to right, then
//! their values are loaded and stored crossed. Nothing is allocated or
//! copied: swapping two arrays exchanges two pointers.

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    fn main_body(ir: &str) -> &str {
        &ir[ir
            .find("define void @lugha_fn_main")
            .expect("main is defined")..]
    }

    #[test]
    fn element_swaps_check_both_bounds_first() {
        let ir = ir("fun main() { let mut xs = [true, false]; let i = 1; swap(xs[0], xs[i]); }");
        let body = main_body(&ir);
        let first_store = body.find("store i8 %byte").expect("an element is written");
        assert_eq!(
            body[..first_store].matches("%in_bounds").count(),
            4,
            "two checks, each defined and used: {ir}"
        );
        assert!(
            body.contains("trunc i8") && body.contains("zext i1"),
            "bool in element layout: {ir}"
        );
    }
}
