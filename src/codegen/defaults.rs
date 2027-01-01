//! Default methods and `?` conversion in codegen:
//! a default's instance stands in for a method a type lacks, and a
//! converted error is boxed like any interface value.

use inkwell::values::BasicValueEnum;

use super::lower::Lowerer;
use crate::check::Type;

impl<'ctx> Lowerer<'ctx> {
    /// `value`, of concrete type `ty`, boxed as a value of interface `to`.
    pub(super) fn box_as(
        &mut self,
        value: BasicValueEnum<'ctx>,
        ty: &Type,
        to: &Type,
    ) -> BasicValueEnum<'ctx> {
        // Another interface's value keeps its box and finds its table.
        if let Type::Interface(..) = ty {
            return self.upcast(value.into_struct_value(), ty, to).into();
        }
        let boxed = self.new_box(ty, value);
        let table = self.table(ty, to);
        self.pair(table, boxed).into()
    }
}

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn a_defaulted_slot_points_at_the_defaults_instance() {
        let ir = ir(
            "interface Fault { fun message(self): string; fun report(self): string = \"e: {self.message()}\"; }\n\
            struct P { t: string }\nimpl Fault for P { fun message(self): string = self.t; }\n\
            fun main(console: Console) { let e: Fault = P { t: \"x\" }; console.println(e.report()); }",
        );
        let table = ir
            .lines()
            .find(|l| l.starts_with("@lugha_vt_P.Fault = "))
            .unwrap();
        assert!(table.contains("@\"lugha_fn_Fault.report<P>\""), "{table}");
        assert!(
            ir.contains("define ptr @\"lugha_fn_Fault.report<P>\"(ptr"),
            "the default compiles once for P: {ir}"
        );
    }

    #[test]
    fn a_generic_interfaces_default_compiles_per_type_and_argument() {
        let ir = ir(
            "interface Source<T> { fun next(mut self): Option<T>; fun skip(mut self): bool = match self.next() { .Some(_) => true, .None => false }; }\n\
            struct Count { n: i64 }\nimpl Source<i64> for Count { fun next(mut self): Option<i64> = Some(self.n); }\n\
            fun drop<T, S: Source<T>>(s: S): bool { let mut t = s; t.skip() }\n\
            fun main() { let b = drop(Count { n: 1 }); }",
        );
        assert!(
            ir.contains("define zeroext i1 @\"lugha_fn_Source<i64>.skip<Count>\"(ptr"),
            "{ir}"
        );
        assert!(
            ir.contains("call zeroext i1 @\"lugha_fn_Source<i64>.skip<Count>\""),
            "{ir}"
        );
    }
}
