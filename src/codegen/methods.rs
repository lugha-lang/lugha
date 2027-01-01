//! Methods in codegen: `lugha_fn_<Type>.<name>` functions
//! whose first parameter is the receiver, and method and associated calls.
//!
//! A `self` receiver is passed like any struct argument: a pointer to a
//! caller-side copy. A `mut self` receiver is the address of the caller's
//! place itself, so the method's writes land there.

use super::function::Signature;

/// A declared method or associated function.
#[derive(Debug, Clone)]
pub(super) struct Method<'ctx> {
    /// The function; `params` exclude the receiver.
    pub signature: Signature<'ctx>,
}

/// The key of a method: `Type.name`, with the type's key (`geometry.Vec2.len`).
pub(super) fn key(owner: &str, name: &str) -> String {
    format!("{owner}.{name}")
}

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    const V: &str = "struct V { x: f64, y: f64 }\nimpl V {\n\
        fun new(x: f64, y: f64): V = V { x: x, y: y };\n\
        fun len_sq(self): f64 = self.x * self.x + self.y * self.y;\n\
        fun scale(mut self, k: f64) { self.x *= k; }\n}\n";

    #[test]
    fn methods_are_receiver_first_functions() {
        let ir = ir(&format!(
            "{V}fun main() {{ let v = V.new(1.0, 2.0); let n = v.len_sq(); }}"
        ));
        assert!(ir.contains("define double @lugha_fn_V.len_sq(ptr"), "{ir}");
        assert!(
            ir.contains("call void @lugha_fn_V.new(ptr sret(%V) %result, double"),
            "{ir}"
        );
    }

    #[test]
    fn mut_self_passes_the_callers_own_place() {
        let ir = ir(&format!(
            "{V}fun main() {{ let mut v = V.new(1.0, 2.0); v.scale(2.0); }}"
        ));
        let main = &ir[ir.find("define void @lugha_fn_main").unwrap()..];
        // `v`'s own slot, under whatever name slot sharing left it,
        // never a copy made for the call.
        assert!(main.contains("call void @lugha_fn_V.scale(ptr %"), "{ir}");
        assert!(!main.contains("%arg"), "{ir}");
    }

    #[test]
    fn element_receivers_are_bounds_checked_first() {
        let ir = ir(&format!(
            "{V}fun main() {{ let mut vs = [V.new(1.0, 1.0)]; vs[0].scale(2.0); }}"
        ));
        let main = &ir[ir.find("define void @lugha_fn_main").unwrap()..];
        // The call sits in the block the bounds check branches to on success.
        let ok = main.find("bounds.ok:").expect("bounds check");
        let call = main.find("call void @lugha_fn_V.scale").expect("call");
        assert!(ok < call && main.contains("icmp ult i64"), "{ir}");
    }
}
