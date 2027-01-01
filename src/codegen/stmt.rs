//! Statements: `let`, assignment, expression statements, loops and jumps.

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn locals_live_in_the_entry_block_at_their_type() {
        let ir = ir("fun main(): i32 { let mut x: i32 = 1; while x < 5 { let y = x; x += y; } x }");
        let body = &ir[ir.find("define i32 @lugha_fn_main").unwrap()..];
        let first_branch = body.find("br ").unwrap();
        assert_eq!(
            body.matches("alloca").count(),
            body[..first_branch].matches("alloca").count(),
            "{ir}"
        );
        assert!(body.contains("alloca i32"), "{ir}");
    }

    #[test]
    fn compound_assignment_uses_the_local_type() {
        let ir =
            ir("fun main() { let mut b: u8 = 250; b += 10; b /= 2; let mut f = 1.5; f *= 2.0; }");
        assert!(ir.contains("@llvm.uadd.with.overflow.i8"), "{ir}");
        assert!(ir.contains("udiv i8"), "{ir}");
        assert!(ir.contains("fmul double"), "{ir}");
    }
}
