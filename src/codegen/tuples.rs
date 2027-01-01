//! Tuples in codegen: a tuple is the named
//! struct `%"(A, B)"`, so most of it is struct code. Here: literals, tuple
//! patterns (each field's address tested, no tag), struct patterns (each
//! written field tested where its struct holds it), and `<` through one
//! `lugha_cmp_<type>(a, b) -> i32` helper per tuple type.

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn tuples_are_named_structs_and_compare_through_ords_block() {
        let ir = ir("fun main() { let t = (1, \"a\"); let b = t < (2, \"b\"); }");
        assert!(ir.contains("%\"(i64, string)\" = type"), "{ir}");
        assert!(ir.contains("Ord@tuple.cmp"), "{ir}");
    }
}
