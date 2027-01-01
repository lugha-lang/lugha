//! Shared boxes in codegen: a
//! `Ref<T>` is a pointer to one counted object holding a `T` in element layout.
//! Copying a `Ref` copies the pointer. `get` hands out a copy of the
//! contents and `set` stores one, so a box is a single holder of whatever
//! it contains, which keeps copy-on-write sound.

use inkwell::values::{BasicValueEnum, PointerValue};

use super::lower::Lowerer;
use crate::check::Type;

impl<'ctx> Lowerer<'ctx> {
    /// A copy of the box's contents: a copy site, so arrays inside are
    /// marked shared before they leave the box.
    pub(super) fn ref_contents(
        &mut self,
        box_ptr: PointerValue<'ctx>,
        inner: &Type,
    ) -> BasicValueEnum<'ctx> {
        let value = self.load_element(box_ptr, inner);
        self.deep_copy(value, inner)
    }
}
