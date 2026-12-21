//! The system's calls from the MIR, through codegen's own: an `$os`
//! call's runtime function, its out-slots and the `Ok`/`Err` (or
//! `Some`/`None`) built from them, stdin's reads, and the table of values
//! C holds. Their operands are
//! borrowed, as codegen's are; what they give is new.

use inkwell::values::BasicValueEnum;

use super::body::Emitter;
use crate::check::Type;
use crate::mir::{Op, Operand};

impl<'ctx> Emitter<'_, 'ctx> {
    /// `op` on `args`, its value of type `ty`; `None` for `()`.
    pub(super) fn system_op(
        &mut self,
        op: &Op,
        args: &[Operand],
        (ty, at): (&Type, usize),
    ) -> Option<BasicValueEnum<'ctx>> {
        let value = match op {
            Op::Os(name) => {
                let values = args.iter().map(|a| self.operand(a)).collect();
                self.l.os_values(name, values, ty)
            }
            Op::ReadLine => self.l.read_line(ty),
            Op::ReadBytes => self.l.read_stdin_bytes(ty),
            // The table keeps its own count of the value.
            Op::HeldPut => {
                let arg_ty = self.operand_type(&args[0]);
                let value = self.operand(&args[0]);
                self.l.rc_retain(value, &arg_ty);
                self.l.held_put_value(value, &arg_ty, at)
            }
            Op::HeldGet => {
                let held = self.operand(&args[0]);
                self.l.held_get_value(held, ty)
            }
            _ => unreachable!("only the system's operations come here"),
        };
        (*ty != Type::Unit).then_some(value)
    }
}
