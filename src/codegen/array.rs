//! Arrays in codegen: allocation, list and repeat literals, and
//! `for x of xs`.
//!
//! An array is a pointer to `{ i64 len, T elems[len] }` on the heap;
//! element sizes and storage live in `codegen::heap`.

use inkwell::IntPredicate;
use inkwell::values::{IntValue, PointerValue};

use super::CodegenError;
use super::heap::ARRAY_HEADER;
use super::lower::{Lowerer, POSITIONED};
use crate::check::Type;

impl<'ctx> Lowerer<'ctx> {
    /// A new array of `len` elements of type `element`, with its length stored.
    pub(super) fn new_array(&mut self, len: IntValue<'ctx>, element: &Type) -> PointerValue<'ctx> {
        let i64_type = self.context.i64_type();
        let size = i64_type.const_int(self.element_size(element), false);
        let data = self
            .builder
            .build_int_mul(len, size, "bytes")
            .expect(POSITIONED);
        let bytes = self
            .builder
            .build_int_add(data, i64_type.const_int(ARRAY_HEADER, false), "bytes")
            .expect(POSITIONED);
        let drop = self.rc_array_drop(element);
        let array = self.new_object(bytes, drop, "array");
        self.builder.build_store(array, len).expect(POSITIONED);
        // A new array is full: `cap == len`.
        let cap = self.capacity_address(array);
        self.builder.build_store(cap, len).expect(POSITIONED);
        array
    }

    /// Runs `body(i)` for `i` in `0..len`.
    pub(super) fn count_loop(
        &mut self,
        len: IntValue<'ctx>,
        mut body: impl FnMut(&mut Self, IntValue<'ctx>) -> Result<(), CodegenError>,
    ) -> Result<(), CodegenError> {
        let i64_type = self.context.i64_type();
        let counter = self.entry_alloca(&Type::I64, "i");
        self.builder
            .build_store(counter, i64_type.const_zero())
            .expect(POSITIONED);
        let (cond, step_block, exit) = (
            self.append("each.cond"),
            self.append("each.body"),
            self.append("each.end"),
        );
        self.branch(cond);
        self.builder.position_at_end(cond);
        let i = self
            .builder
            .build_load(i64_type, counter, "i")
            .expect(POSITIONED)
            .into_int_value();
        let more = self
            .builder
            .build_int_compare(IntPredicate::SLT, i, len, "more")
            .expect(POSITIONED);
        self.builder
            .build_conditional_branch(more, step_block, exit)
            .expect(POSITIONED);
        self.builder.position_at_end(step_block);
        body(self, i)?;
        // Can't overflow: `i < len` held.
        let next = self
            .builder
            .build_int_add(i, i64_type.const_int(1, false), "next")
            .expect(POSITIONED);
        self.builder.build_store(counter, next).expect(POSITIONED);
        self.branch(cond);
        self.builder.position_at_end(exit);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn negative_repeat_counts_panic() {
        let ir = ir("fun main() { let n = 2; let xs = [0; n]; }");
        assert!(
            ir.contains("icmp slt i64") && ir.contains("negative array length"),
            "{ir}"
        );
    }

    #[test]
    fn a_string_loop_reads_bytes_past_the_string_header() {
        let ir = ir("fun main(console: Console) { for b of \"ab\" { console.print(b); } }");
        assert!(ir.contains("%offset = add i64 %scaled, 8"), "{ir}");
        assert!(ir.contains("load i8"), "{ir}");
    }
}
