//! `include_bytes` and `include_str`: the bytes the
//! checker read (`Checked::includes`) as private constant globals in the
//! heap layout, so nothing is copied when the program starts. A `string` is
//! laid out as a string literal; a `u8[]` has its shared bit set, so
//! copy-on-write clones it before any write and read-only memory is never
//! written.

use inkwell::module::Linkage;
use inkwell::values::PointerValue;

use super::lower::Lowerer;
use crate::ast::Expr;

impl<'ctx> Lowerer<'ctx> {
    /// The value of the include call `call`: a pointer to its global.
    pub(super) fn included(&mut self, call: &Expr) -> PointerValue<'ctx> {
        let included = self.includes[&call.id].clone();
        if included.text {
            let text = std::str::from_utf8(&included.bytes).expect("checked: E0448 otherwise");
            return self.string_literal(text);
        }
        self.included_bytes(&included.bytes)
    }

    /// A `u8[]` of `bytes`: a pointer to one read-only global per file,
    /// however many calls name it.
    pub(super) fn included_bytes(&mut self, bytes: &std::sync::Arc<[u8]>) -> PointerValue<'ctx> {
        let key = std::sync::Arc::as_ptr(bytes) as *const u8 as usize;
        if let Some(&ptr) = self.include_globals.get(&key) {
            return ptr;
        }
        let i64_type = self.context.i64_type();
        let len = bytes.len() as u64;
        let header = [
            i64_type.const_int(len, false).into(),
            // Full; an immortal count makes any write clone it first.
            i64_type.const_int(len, false).into(),
            self.context.const_string(bytes, false).into(),
        ];
        let header = self.immortal_header(header.to_vec());
        let value = self.context.const_struct(&header, false);
        let global = self.module.add_global(value.get_type(), None, "bytes");
        global.set_initializer(&value);
        global.set_constant(true);
        global.set_linkage(Linkage::Private);
        global.set_unnamed_addr(true);
        global.set_alignment(8);
        let ptr = self.past_header(global);
        self.include_globals.insert(key, ptr);
        ptr
    }
}
