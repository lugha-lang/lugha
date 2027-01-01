//! Operators in codegen. An operator the checker gave a block calls that
//! block's method (`lugha_fn_Vec2.add@Add`, or a built-in type's block's
//! instance), receiver first like any `self` method. Everything else
//! (numbers, strings, and so every instance of a `T: Num` body at a number
//! type) keeps the built-in operator, so `add<i64>` is a plain checked `add`.

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    const VEC2: &str = "struct Vec2 { x: f64, y: f64 }\n\
        impl Add for Vec2 { fun add(self, o: Vec2): Vec2 = Vec2 { x: self.x + o.x, y: self.y + o.y }; }\n\
        impl Neg for Vec2 { fun neg(self): Vec2 = Vec2 { x: -self.x, y: -self.y }; }\n";

    #[test]
    fn user_types_call_their_blocks_methods() {
        let ir = ir(&format!(
            "{VEC2}fun main() {{ let mut a = Vec2 {{ x: 1.0, y: 2.0 }}; let b = a + -a; a += b; }}"
        ));
        let main = &ir[ir.find("define void @lugha_fn_main").unwrap()..];
        assert_eq!(
            main.matches("call void @\"lugha_fn_Vec2.add@Add\"(ptr sret(%Vec2)")
                .count(),
            2,
            "{ir}"
        );
        assert!(main.contains("@\"lugha_fn_Vec2.neg@Neg\"("), "{ir}");
    }

    #[test]
    fn each_right_hand_type_and_a_number_on_the_left_has_its_block() {
        let ir = ir("struct V { x: f64 }\n\
            impl Mul for V { fun mul(self, w: V): V = w; }\n\
            impl Mul<f64> for V { fun mul(self, k: f64): V = self; }\n\
            impl Mul<V> for f64 { fun mul(self, v: V): V = v; }\n\
            fun main() { let v = V { x: 1.0 }; let a = v * v; let b = v * 2.0; let c = 2.0 * v; }");
        assert!(ir.contains("@\"lugha_fn_V.mul@Mul\"("), "{ir}");
        assert!(ir.contains("@\"lugha_fn_V.mul@Mul<f64>\"("), "{ir}");
        assert!(ir.contains("Mul<V>@f64.mul"), "{ir}");
    }

    #[test]
    fn brackets_on_user_types_call_index_and_set_index() {
        let ir = ir("struct B { xs: i64[] }\nimpl B {\n\
            fun index(self, i: i64): i64 = self.xs[i];\n\
            fun set_index(mut self, i: i64, v: i64) { self.xs[i] = v; }\n}\n\
            fun main() { let mut b = B { xs: [1, 2] }; b[0] = b[1]; }");
        let main = &ir[ir.find("define void @lugha_fn_main").unwrap()..];
        assert!(main.contains("call i64 @lugha_fn_B.index("), "{ir}");
        assert!(main.contains("call void @lugha_fn_B.set_index("), "{ir}");
    }
}
