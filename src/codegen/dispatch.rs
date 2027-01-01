//! Using interface values in codegen: calls through
//! a value's table, and copies through its copy slot. Building them is in
//! `codegen::interfaces`.

use inkwell::values::{BasicValueEnum, PointerValue, StructValue, ValueKind};

use super::lower::{Lowerer, POSITIONED};

impl<'ctx> Lowerer<'ctx> {
    /// A copy of interface value `pair`: the same table, and a new box from
    /// the table's copy slot.
    pub(super) fn copy_interface(&mut self, pair: StructValue<'ctx>) -> BasicValueEnum<'ctx> {
        let (table, boxed) = self.parts(pair);
        let ptr = self.context.ptr_type(Default::default());
        let copy = self.slot(table, 1);
        let fn_type = ptr.fn_type(&[ptr.into()], false);
        let call = self
            .builder
            .build_indirect_call(fn_type, copy, &[boxed.into()], "copy")
            .expect(POSITIONED);
        let ValueKind::Basic(copy) = call.try_as_basic_value() else {
            unreachable!("a box copy returns the new box")
        };
        self.pair(table, copy.into_pointer_value()).into()
    }

    /// The table and the box of an interface value.
    pub(super) fn parts(
        &self,
        pair: StructValue<'ctx>,
    ) -> (PointerValue<'ctx>, PointerValue<'ctx>) {
        let part = |i, name| {
            self.builder
                .build_extract_value(pair, i, name)
                .expect("a pair has 2 fields")
                .into_pointer_value()
        };
        (part(0, "table"), part(1, "box"))
    }

    /// The pointer in slot `index` of `table`. Every table starts with the
    /// identity and copy slots, so a two-pointer view reaches those; method
    /// slots use the interface's full table type.
    pub(super) fn slot(&self, table: PointerValue<'ctx>, index: u32) -> PointerValue<'ctx> {
        let ptr = self.context.ptr_type(Default::default());
        let fields = vec![ptr.into(); index as usize + 1];
        let view = self.context.struct_type(&fields, false);
        let at = self
            .builder
            .build_struct_gep(view, table, index, "slot.at")
            .expect("the slot exists");
        self.builder
            .build_load(ptr, at, "slot")
            .expect(POSITIONED)
            .into_pointer_value()
    }
}

#[cfg(test)]
mod tests {
    use crate::codegen::interfaces::tests::{SHAPES, body};
    use crate::codegen::test_util::ir;

    #[test]
    fn calls_load_the_slot_and_pass_the_box() {
        let ir = ir(&format!(
            "{SHAPES}fun f(s: Shape): f64 = s.area();\nfun main() {{ let n = f(Circle {{ r: 1.0 }}); }}"
        ));
        let f = body(&ir, "f");
        assert!(f.contains("load ptr"), "{f}");
        assert!(f.contains("call double %"), "an indirect call: {f}");
    }

    #[test]
    fn a_copy_holds_the_box_instead_of_copying_it() {
        let ir = ir(&format!(
            "{SHAPES}fun main(console: Console) {{ let a: Shape = Circle {{ r: 1.0 }}; let b = a; console.println(a.area() + b.area()); }}"
        ));
        let main = body(&ir, "main");
        assert!(main.contains("call void @lugha_rc_inc("), "{ir}");
        assert!(!main.contains("@lugha_copy_5Shape("), "{ir}");
    }

    #[test]
    fn type_patterns_compare_the_identity_slot() {
        let ir = ir(&format!(
            "{SHAPES}fun f(s: Shape): f64 = match s {{ c: Circle => c.r, _: Square => 1.0, _ => 0.0 }};\nfun main() {{ let n = f(Circle {{ r: 1.0 }}); }}"
        ));
        let f = body(&ir, "f");
        assert!(
            f.contains("icmp eq ptr") && f.contains("@lugha_type_Circle"),
            "{f}"
        );
        assert!(f.contains("@lugha_type_Square"), "{f}");
        assert!(
            !f.contains("switch"),
            "type patterns use the arm chain: {f}"
        );
    }

    #[test]
    fn generic_interface_values_use_tables_named_with_their_arguments() {
        let ir = ir("interface Source<T> {\n\
                fun next(mut self): Option<T>;\n\
                fun skip(mut self): bool = match self.next() { .Some(_) => true, .None => false };\n\
            }\n\
            struct Count { n: i64 }\nimpl Source<i64> for Count { fun next(mut self): Option<i64> = Some(self.n); }\n\
            struct Words { at: i64 }\nimpl Source<string> for Words { fun next(mut self): Option<string> = None; }\n\
            fun main() {\n\
                let mut s: Source<i64> = Count { n: 1 };\n\
                let b = s.skip();\n\
                let mut w: Source<string> = Words { at: 0 };\n\
                let x = w.next();\n\
            }");
        let table = ir
            .lines()
            .find(|l| l.starts_with("@\"lugha_vt_Count.Source<i64>\" = "))
            .unwrap_or_else(|| panic!("a table for Count as Source<i64>: {ir}"));
        assert!(
            table.contains("@\"lugha_fn_Count.next@Source<i64>\""),
            "{table}"
        );
        assert!(
            table.contains("@\"lugha_fn_Source<i64>.skip<Count>\""),
            "the default's slot: {table}"
        );
        let main = body(&ir, "main");
        assert!(
            main.contains("call void %") && main.contains("sret(%\"Option<string>\")"),
            "a dynamic call at the substituted signature: {main}"
        );
    }
}
