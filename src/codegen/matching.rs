//! `match` in codegen: the scrutinee is evaluated once; enums
//! and integers branch with `switch`, strings with a chain of comparisons.
//! Each arm stores its value into one result slot, loaded at the join.
//! Matches with nested patterns or guards go arm by arm (`codegen::patterns`).

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn enum_values_share_payloads_and_constructions_copy_places() {
        let src = "enum J { B(i64[]), I }\nfun main() { let xs = [1]; let a = J.B(xs); let b = a; debug(xs[0]); }";
        let ir = ir(src);
        // `xs` is used later, so building the variant holds it rather than
        // copying it.
        assert!(
            body_of_main(&ir).contains("call void @lugha_rc_inc("),
            "{ir}"
        );
        assert!(!ir.contains("call void @llvm.memcpy"), "{ir}");
    }

    fn body_of_main(ir: &str) -> &str {
        let at = ir.find("define void @lugha_fn_main(").expect("main");
        &ir[at..at + ir[at..].find("\n}").expect("a body ends")]
    }
}
