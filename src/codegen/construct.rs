//! Building enum and `Option` values in codegen: `E.V(args)`,
//! `E.V`, `Some(x)` and `None`. Payloads are evaluated left to right and
//! stored like any value; a slot that leads back to the enum gets a heap
//! copy and holds its pointer.

use inkwell::values::BasicValueEnum;

use super::lower::{Lowerer, POSITIONED};
use crate::check::Type;

impl<'ctx> Lowerer<'ctx> {
    /// Builds `variant` of enum `ty` from payload values already lowered.
    pub(super) fn construct_values(
        &mut self,
        ty: &Type,
        variant: &str,
        values: Vec<BasicValueEnum<'ctx>>,
    ) -> BasicValueEnum<'ctx> {
        let (tag, payloads) = self.variant(ty, variant);
        let slot = self.entry_alloca(ty, "enum");
        let named = self
            .context
            .get_struct_type(&ty.to_string())
            .expect("declared before lowering");
        let at = self
            .builder
            .build_struct_gep(named, slot, 0, "tag.at")
            .expect("enums have two fields");
        let tag = self.context.i32_type().const_int(u64::from(tag), false);
        self.builder.build_store(at, tag).expect(POSITIONED);
        for (i, (value, payload)) in values.into_iter().zip(&payloads).enumerate() {
            let index = u32::try_from(i).expect("payload count fits in u32");
            let address = self.payload_address(ty, slot, &payloads, index);
            if self.indirect(ty, payload) {
                // The slot holds a pointer to a heap copy, made once and never mutated.
                let size = self
                    .context
                    .i64_type()
                    .const_int(self.element_size(payload), false);
                let drop = self.rc_box_drop(payload);
                let heap = self.new_object(size, drop, "boxed");
                self.store_element(heap, payload, value);
                self.builder.build_store(address, heap).expect(POSITIONED);
            } else {
                self.store_element(address, payload, value);
            }
        }
        self.builder
            .build_load(named, slot, "enum.value")
            .expect(POSITIONED)
    }
}
