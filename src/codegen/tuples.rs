//! Tuples in codegen: a tuple is the named
//! struct `%"(A, B)"`, so most of it is struct code. Here: literals, tuple
//! patterns (each field's address tested, no tag), struct patterns (each
//! written field tested where its struct holds it), and `<` through one
//! `lugha_cmp_<type>(a, b) -> i32` helper per tuple type.

use inkwell::IntPredicate;
use inkwell::basic_block::BasicBlock;
use inkwell::values::{BasicValueEnum, IntValue, ValueKind};

use super::CodegenError;
use super::lower::{Lowerer, POSITIONED};
use super::patterns::Subject;
use super::value::llvm_type;
use crate::ast::{BinOp, Expr, Ident, Pattern};
use crate::check::Type;

impl<'ctx> Lowerer<'ctx> {
    /// `(a, b, …)`: each element stored in its field, as a struct literal's.
    pub(super) fn tuple_literal(
        &mut self,
        expr: &Expr,
        given: &[Expr],
    ) -> Result<BasicValueEnum<'ctx>, CodegenError> {
        let ty = self.ty(expr);
        // `()`: the unit value.
        if ty == Type::Unit {
            return Ok(super::value::unit_value(self.context));
        }
        let fields = self.structs[&ty.to_string()].clone();
        let mut aggregate = llvm_type(self.context, &ty).into_struct_type().get_undef();
        for (index, (value, (_, field_ty))) in given.iter().zip(&fields).enumerate() {
            let value = self.value_for_store(value, field_ty)?;
            let stored = self.stored_form(value, field_ty);
            let index = u32::try_from(index).expect("element count fits in u32");
            aggregate = self
                .builder
                .build_insert_value(aggregate, stored, index, "tuple")
                .expect(POSITIONED)
                .into_struct_value();
        }
        Ok(aggregate.into())
    }

    /// `(p, q, …)` against a tuple `subject`: each element's pattern against
    /// its field, jumping to `next` on the first mismatch.
    pub(super) fn test_tuple(
        &mut self,
        given: &[Pattern],
        subject: Subject<'ctx>,
        ty: &Type,
        next: BasicBlock<'ctx>,
    ) {
        // `()` always matches: there is nothing to test.
        if given.is_empty() {
            return;
        }
        let slot = match subject {
            Subject::At(slot) => slot,
            Subject::Value(value) => {
                let slot = self.entry_alloca(ty, "tuple");
                self.builder.build_store(slot, value).expect(POSITIONED);
                slot
            }
        };
        let struct_type = llvm_type(self.context, ty).into_struct_type();
        let fields = self.structs[&ty.to_string()].clone();
        for (index, (pattern, (_, field_ty))) in given.iter().zip(&fields).enumerate() {
            let index = u32::try_from(index).expect("element count fits in u32");
            let address = self
                .builder
                .build_struct_gep(struct_type, slot, index, "element")
                .expect("the element exists");
            self.test(pattern, Subject::At(address), field_ty, next, false);
        }
    }

    /// Tests a struct pattern's written `fields` against `subject` of
    /// struct type `ty`, each where the struct holds it; unwritten fields
    /// match anything.
    pub(super) fn test_struct(
        &mut self,
        fields: &[(Ident, Pattern)],
        subject: Subject<'ctx>,
        ty: &Type,
        next: BasicBlock<'ctx>,
    ) {
        if fields.is_empty() {
            return;
        }
        let slot = match subject {
            Subject::At(slot) => slot,
            Subject::Value(value) => {
                let slot = self.entry_alloca(ty, "struct");
                self.builder.build_store(slot, value).expect(POSITIONED);
                slot
            }
        };
        let struct_type = llvm_type(self.context, ty).into_struct_type();
        for (field, pattern) in fields {
            let (index, field_ty) = self.field_index(ty, &field.name);
            let address = self
                .builder
                .build_struct_gep(struct_type, slot, index, "field")
                .expect("the field exists");
            // An extern struct's C integer is held at C's width: the
            // pattern sees it widened, as a read of the field does.
            if let Type::CInt(c) = &field_ty {
                let held = self.load_element(address, &field_ty);
                let value = self.c_int_in(held, &field_ty);
                self.test(pattern, Subject::Value(value), &c.kind.lugha(), next, false);
                continue;
            }
            self.test(pattern, Subject::At(address), &field_ty, next, false);
        }
    }

    /// `a op b` for an ordering `op` on tuples of type `ty`.
    pub(super) fn tuple_order(
        &mut self,
        op: BinOp,
        a: BasicValueEnum<'ctx>,
        b: BasicValueEnum<'ctx>,
        ty: &Type,
    ) -> IntValue<'ctx> {
        let sign = self.order_of(a, b, ty);
        let predicate = match op {
            BinOp::Lt => IntPredicate::SLT,
            BinOp::Le => IntPredicate::SLE,
            BinOp::Gt => IntPredicate::SGT,
            _ => IntPredicate::SGE,
        };
        let zero = self.context.i32_type().const_zero();
        self.builder
            .build_int_compare(predicate, sign, zero, "tuple.cmp")
            .expect(POSITIONED)
    }

    /// −1, 0 or 1 as `a` is less than, equal to or greater than `b`.
    fn order_of(
        &mut self,
        a: BasicValueEnum<'ctx>,
        b: BasicValueEnum<'ctx>,
        ty: &Type,
    ) -> IntValue<'ctx> {
        let i32_type = self.context.i32_type();
        if *ty == Type::String {
            let params = [Type::String, Type::String];
            let cmp = self.runtime("lugha_rt_str_cmp", &params, Some(Type::I32));
            let call = self
                .builder
                .build_call(cmp, &[a.into(), b.into()], "cmp")
                .expect(POSITIONED);
            let ValueKind::Basic(sign) = call.try_as_basic_value() else {
                unreachable!("str_cmp returns an i32")
            };
            return sign.into_int_value();
        }
        // A struct, enum or tuple: its `Ord`'s `cmp`.
        if super::ordering::user_ordered(ty) {
            return self.user_order(a, b, ty);
        }
        let less = self.compare(BinOp::Lt, ty.clone(), a, b);
        let more = self.compare(BinOp::Gt, ty.clone(), a, b);
        let (minus, one, zero) = (
            i32_type.const_all_ones(),
            i32_type.const_int(1, false),
            i32_type.const_zero(),
        );
        let above = self
            .builder
            .build_select(more, one, zero, "above")
            .expect(POSITIONED);
        self.builder
            .build_select(less, minus.into(), above, "order")
            .expect(POSITIONED)
            .into_int_value()
    }
}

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
