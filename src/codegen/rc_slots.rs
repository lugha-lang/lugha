//! Who releases what: temporaries, owned locals,
//! and every exit of a function.
//!
//! A fresh value (a call's result, a literal, a concatenation) goes into a
//! temporary slot of its own, released at the end of the statement that
//! made it, unless a store takes it over first by emptying the slot. A
//! `let` local owns its slot, released when its block ends or a `break`,
//! `continue` or `return` leaves it. Every slot is emptied at the start of
//! the statement that made it (the function's entry, outside any), so a
//! path that never filled it releases nothing; a released slot is emptied,
//! so nothing is released twice. A slot is live only within its statement,
//! so slots of different statements can share stack space.

use inkwell::values::BasicValueEnum;

use super::lower::{Lowerer, POSITIONED};
use crate::check::Type;

/// A statement being lowered.
pub(super) struct Statement {
    /// The temporaries it made, released at its end.
    pub(super) temps: Vec<usize>,
}

/// The slots of the function being lowered.
#[derive(Default)]
pub(super) struct RcSlots {
    /// The statements being lowered, innermost last.
    pub(super) statements: Vec<Statement>,
    /// Temporaries made outside any statement (a function's tail), emptied
    /// at its entry and released when it returns.
    pub(super) outside: Vec<usize>,
    /// Per block being lowered (in step with the `defer` lists), its owned
    /// locals.
    pub(super) blocks: Vec<Vec<usize>>,
}

impl<'ctx> Lowerer<'ctx> {
    /// After the entry returns: its arguments are released, so the report
    /// at exit counts only what the program lost. Constants are immortal.
    pub(super) fn rc_after_entry(
        &mut self,
        params: &[Type],
        args: &[inkwell::values::BasicMetadataValueEnum<'ctx>],
    ) {
        let stop = self.runtime("lugha_rt_rc_stop_threads", &[], None);
        self.builder.build_call(stop, &[], "").expect(POSITIONED);
        for (arg, ty) in args.iter().zip(params) {
            if let Ok(value) = BasicValueEnum::try_from(*arg) {
                self.rc_release(value, ty);
            }
        }
    }
}
