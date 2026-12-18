//! Lowering `shield within ms { body }`: the block the parser made of it
//! (`$os.shield_enter(ms)`, a `defer` of `$os.shield_exit()`, the body),
//! with a pad of its own at its edge, as a scope's body has. An unwind out
//! of the block stops there and goes on past it, unless it is the
//! shield's cut-off: a shield entered while its task already unwinds (in
//! a `defer`) is cut off at its deadline by a second unwind, which only
//! its own pad may stop, giving the first one back; the code after the
//! shield then runs. So inside a `defer`'s unwind chain, a shield's body
//! still gets unwind blocks.

use super::lower::Lowerer;
use super::lower_expr::Value;
use super::{Const, Op, Operand, Terminator, Ty};
use crate::ast::{Block, Expr};

/// What a cut-off shield with a value ends the run with: there is no value
/// to go on with.
const LOST: &str = "a shield with a value was cut off at its deadline while its task unwound";

impl Lowerer<'_> {
    /// `shield within ms { body }`: the body's value.
    pub(super) fn shield_expr(&mut self, expr: &Expr, block: &Block) -> Value {
        let ty = self.ty_of(expr)?;
        let outer = self.unwind;
        let was = std::mem::replace(&mut self.unwinding, false);
        let pad = self.block();
        self.set_unwind(Some(pad));
        let lowered = self.scoped(block);
        self.unwinding = was;
        let value = lowered?;
        let result = match &ty {
            Some(Ty::Unit) | None => None,
            Some(ty) => Some(self.local(ty.clone(), None)),
        };
        let end = self.block();
        if self.current.is_some() {
            self.arm_end(value, result, end);
        }
        // The pad: its own call goes where an unwind went before.
        self.unwind = if was { None } else { outer };
        self.enter(pad);
        let cut = self.rt(Op::ShieldCaught, Vec::new(), Ty::Bool, 0);
        let (go_on, resume) = (self.block(), self.block());
        self.terminate(Terminator::Branch {
            cond: cut,
            then: go_on,
            else_: resume,
        });
        self.enter(resume);
        self.terminate(self.unwind.map_or(Terminator::Resume, Terminator::Goto));
        self.enter(go_on);
        // Only a `()` shield goes on after a cut-off.
        if ty == Some(Ty::Unit) {
            self.goto(end);
        } else {
            let message = Operand::Const(Const::Str(LOST.to_string()));
            self.terminate(Terminator::Panic(message));
        }
        self.enter(end);
        self.rt(Op::ShieldEnd, Vec::new(), Ty::Unit, 0);
        match (ty, result) {
            (Some(Ty::Unit), _) => Ok(Some(super::lower::unit())),
            (Some(_), Some(result)) => Ok(Some(Operand::local(result))),
            _ => {
                self.terminate(Terminator::Unreachable);
                Ok(None)
            }
        }
    }
}
