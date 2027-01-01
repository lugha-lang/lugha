//! The derive intrinsics that walk two values or thread one through the
//! fields: `derive.all`, `derive.fold`,
//! `derive.index`, `derive.address`, and `==` calling `Eq`'s `eq`. Kept
//! apart from `codegen::derive` for the 500-line limit.

use inkwell::values::BasicValueEnum;

use super::lower::{Lowerer, POSITIONED};
use crate::check::Type;

impl<'ctx> Lowerer<'ctx> {
    /// `derive.index(x)` (the tag, widened) or `derive.address(x)`.
    pub(super) fn index_or_address(
        &mut self,
        x: BasicValueEnum<'ctx>,
        ty: &Type,
        op: &str,
    ) -> inkwell::values::IntValue<'ctx> {
        let i64_type = self.context.i64_type();
        if op == "address" {
            return self
                .builder
                .build_ptr_to_int(x.into_pointer_value(), i64_type, "address")
                .expect(POSITIONED);
        }
        let held = self.entry_alloca(ty, "value");
        self.builder.build_store(held, x).expect(POSITIONED);
        let tag = self.tag(ty, held);
        self.builder
            .build_int_z_extend(tag, i64_type, "index")
            .expect(POSITIONED)
    }
}
