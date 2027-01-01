//! Global constants: one global `lugha_const_<key>`
//! each, filled by `lugha_const_init` before `main` in `Checked::consts`
//! order; a read loads the global (and copies it as any place is copied).

use super::lower::Lowerer;
use super::value::llvm_type;
use crate::check::{Type, symbol};

impl<'ctx> Lowerer<'ctx> {
    /// A zeroed global for every constant.
    pub(super) fn declare_consts(&mut self, consts: &[(String, Type)]) {
        for (key, ty) in consts {
            let llvm = llvm_type(self.context, ty);
            let name = format!("lugha_const_{}", symbol(key));
            let global = self.module.add_global(llvm, None, &name);
            global.set_initializer(&llvm.const_zero());
            self.const_globals.insert(key.clone(), (global, ty.clone()));
        }
    }
}
