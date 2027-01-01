//! Expressions: literals, names, unary operators, short-circuit `&&`/`||`,
//! and dispatch to arithmetic, casts, calls, blocks and `if`.

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn negated_literals_are_single_constants() {
        let ir = ir("fun main(): i32 { let m: i32 = -2147483648; m }");
        assert!(ir.contains("i32 -2147483648"), "{ir}");
        assert!(!ir.contains("sub i32 0"), "{ir}");
    }

    #[test]
    fn f64_negation_is_fneg() {
        let ir = ir("fun main() { let x = 2.5; let y = -x; }");
        assert!(ir.contains("fneg double"), "{ir}");
    }
}
