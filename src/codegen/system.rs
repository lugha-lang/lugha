//! The system's calls from the MIR, through codegen's own: an `$os`
//! call's runtime function, its out-slots and the `Ok`/`Err` (or
//! `Some`/`None`) built from them, stdin's reads, the table of values
//! C holds, and the stack of boxes being printed. Their operands are
//! borrowed, as codegen's are; what they give is new.

use inkwell::IntPredicate;
use inkwell::values::BasicValueEnum;

use super::body::Emitter;
use crate::check::Type;
use crate::codegen::lower::POSITIONED;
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
            Op::Flush => {
                self.l.rt("lugha_rt_flush", &[], None, &[]);
                return None;
            }
            // LLVM's `-O2` passes then drop the print it guards.
            Op::Debugging => {
                let on = u64::from(!self.l.release);
                self.l.context.bool_type().const_int(on, false).into()
            }
            // The runtime ends the test as skipped, naming where.
            Op::TestSkip => {
                let reason = self.operand(&args[0]);
                let file = self.l.file_name(at);
                let (line, col) = self.l.source.line_col(at);
                let i64_type = self.l.context.i64_type();
                let (line, col) = (line as u64, col as u64);
                let args = [
                    reason,
                    file.into(),
                    i64_type.const_int(line, false).into(),
                    i64_type.const_int(col, false).into(),
                ];
                let ty = [Type::String, Type::String, Type::I64, Type::I64];
                self.l.rt("lugha_rt_test_skip", &ty, None, &args);
                return None;
            }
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
            // The runtime's own stack of boxes being printed, per task.
            Op::ShowEnter => {
                let box_ptr = self.operand(&args[0]);
                let entered = (self.l)
                    .rt(
                        "lugha_rt_show_enter",
                        &[Type::String],
                        Some(Type::I32),
                        &[box_ptr],
                    )
                    .expect("returns whether the box is new")
                    .into_int_value();
                let zero = entered.get_type().const_zero();
                (self.l.builder)
                    .build_int_compare(IntPredicate::NE, entered, zero, "fresh")
                    .expect(POSITIONED)
                    .into()
            }
            Op::ShowLeave => {
                self.l.rt("lugha_rt_show_leave", &[], None, &[]);
                return None;
            }
            _ => unreachable!("only the system's operations come here"),
        };
        (*ty != Type::Unit).then_some(value)
    }
}
