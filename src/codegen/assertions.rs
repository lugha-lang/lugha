//! `skip(reason)`: the runtime ends the test as skipped. The assertions
//! are prelude functions marked `@caller_location`.

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn a_failed_assertion_panics_with_both_values() {
        let ir = ir("fun main() { assert(1 < 2); assert_eq(1, 2); assert_ne(\"a\", \"b\"); }");
        assert!(ir.contains("assertion failed"), "{ir}");
        assert!(ir.contains("assert_eq failed: left "), "{ir}");
        assert!(ir.contains("assert_ne failed: both "), "{ir}");
        assert!(ir.contains("call void @lugha_rt_panic"), "{ir}");
    }
}
