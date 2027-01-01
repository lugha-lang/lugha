//! Local variables: block scopes, and stack slots in the entry block.

use inkwell::values::PointerValue;

use super::lower::{Lowerer, POSITIONED};
use super::value::llvm_type;
use crate::check::Type;

impl<'ctx> Lowerer<'ctx> {
    /// Allocates a stack slot at the top of the entry block, so `mem2reg` can
    /// promote it and loops don't allocate once per iteration.
    pub(super) fn entry_alloca(&self, ty: &Type, name: &str) -> PointerValue<'ctx> {
        let function = self
            .function
            .expect("locals are allocated inside a function");
        let entry = function
            .get_first_basic_block()
            .expect("functions start with an entry block");
        let builder = self.context.create_builder();
        match entry.get_first_instruction() {
            Some(first) => builder.position_before(&first),
            None => builder.position_at_end(entry),
        }
        builder
            .build_alloca(llvm_type(self.context, ty), name)
            .expect(POSITIONED)
    }
}
