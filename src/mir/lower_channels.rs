//! Lowering what waits on channels beyond a single call: `for x of rx`,
//! a receive at each turn until the channel is closed and empty, and
//! `select`, one runtime call over every arm (each channel, and a send's
//! value, evaluated first in written order) whose index picks the arm
//! that runs: a channel arm's number, `-1` for `default`, `-2` for
//! `after`. A receiving arm takes what it got with `rt.received`.

use super::lower::{Lowerer, unit};
use super::lower_expr::Value;
use super::lower_operators::I64;

/// `i64`, as an integer type.
const INT: super::IntTy = super::IntTy {
    bits: 64,
    signed: true,
};
use super::{
    Arm, BinOp, Const, Op, Operand, Place, Projection, Rvalue, Terminator, Ty, Unsupported,
};
use crate::ast::{Block, Expr, ExprKind, Ident, SelectArm, SelectKind};

impl Lowerer<'_> {
    /// `for var of rx { body }`: each value received, until `None`.
    pub(super) fn for_of_receiver(
        &mut self,
        label: Option<&Ident>,
        var: &Ident,
        rx: &Expr,
        element: Ty,
        body: &Block,
    ) -> Result<(), Unsupported> {
        let Some(op) = self.expr(rx)? else {
            return Ok(());
        };
        let end = self.value_ty(rx)?;
        let receiver = self.local(end, None);
        self.assign_local(receiver, Rvalue::Use(op));
        let head = self.block();
        self.goto(head);
        self.enter(head);
        self.tick();
        let option = Ty::Option(Box::new(element.clone()));
        let got = self.rt(
            Op::Recv,
            vec![Operand::local(receiver)],
            option,
            rx.span.start,
        );
        let Operand::Place(got) = got else {
            unreachable!("a runtime call's value is a local")
        };
        let (inside, exit) = (self.block(), self.block());
        self.terminate(Terminator::SwitchVariant {
            place: got.clone(),
            targets: vec![(1, "Some".into(), inside)],
            otherwise: exit,
        });
        self.enter(inside);
        self.scopes.push(Vec::new());
        let each = self.local(element, Some(var.name.clone()));
        let payload = got.project(Projection::Payload {
            variant: "Some".into(),
            index: 0,
            boxed: false,
        });
        self.assign_local(each, Rvalue::Use(Operand::Place(payload)));
        self.bind(&var.name, each);
        let looped = self.in_loop(label, head, exit, None, body);
        self.scopes.pop();
        looped?;
        self.enter(exit);
        Ok(())
    }

    /// `select { arms }`.
    pub fn select(&mut self, expr: &Expr, arms: &[SelectArm]) -> Value {
        let ty = self.ty_of(expr)?;
        let (mut kinds, mut operands, mut after, mut default) =
            (Vec::new(), Vec::new(), None, false);
        for arm in arms {
            let (kind, call) = match &arm.kind {
                SelectKind::Recv { call, .. } => (Arm::Recv, call),
                SelectKind::Send(call) => (Arm::Send, call),
                SelectKind::After(ms) => {
                    let Some(ms) = self.expr(ms)? else {
                        return Ok(None);
                    };
                    after = Some(self.settle(ms, &[], I64));
                    continue;
                }
                SelectKind::Default(_) => {
                    default = true;
                    continue;
                }
            };
            let ExprKind::Call(callee, args) = &call.kind else {
                unreachable!("the parser checked a select arm's call")
            };
            let ExprKind::Field(chan, _) = &callee.kind else {
                unreachable!("the parser checked a select arm's method call")
            };
            for part in std::iter::once(&**chan).chain(args) {
                let ty = self.value_ty(part)?;
                let Some(value) = self.expr(part)? else {
                    return Ok(None);
                };
                operands.push(self.settle(value, &[expr], ty));
            }
            kinds.push(kind);
        }
        let op = Op::Select {
            arms: kinds,
            after: after.is_some(),
            default,
        };
        operands.extend(after.clone());
        let index = self.rt(op, operands, I64, expr.span.start);
        let result = match &ty {
            Some(Ty::Unit) | None => None,
            Some(ty) => Some(self.local(ty.clone(), None)),
        };
        let join = self.block();
        let mut number = 0;
        for arm in arms {
            let this = match &arm.kind {
                SelectKind::Recv { .. } | SelectKind::Send(_) => {
                    number += 1;
                    number - 1
                }
                SelectKind::Default(_) => -1,
                SelectKind::After(_) => -2,
            };
            let is = Rvalue::Binary(
                BinOp::Eq,
                I64,
                index.clone(),
                Operand::Const(Const::Int(this, INT)),
                0,
            );
            let is = self.temp(Ty::Bool, is);
            let (yes, no) = (self.block(), self.block());
            self.terminate(Terminator::Branch {
                cond: is,
                then: yes,
                else_: no,
            });
            self.enter(yes);
            self.scopes.push(Vec::new());
            let value = self.arm(arm, usize::try_from(this).ok());
            self.scopes.pop();
            self.arm_end(value?, result, join);
            self.enter(no);
        }
        self.terminate(Terminator::Unreachable);
        if ty.is_none() {
            return Ok(None);
        }
        self.enter(join);
        Ok(Some(result.map_or_else(unit, Operand::local)))
    }

    /// One `select` arm's body, a receiving arm's value bound first.
    /// `number`, a channel arm's, as `Select` counts them.
    fn arm(&mut self, arm: &SelectArm, number: Option<usize>) -> Value {
        if let (SelectKind::Recv { binding, call }, Some(number)) = (&arm.kind, number) {
            let ty = self.value_ty(call)?;
            let got = self.rt(
                Op::Received { arm: number },
                Vec::new(),
                ty,
                call.span.start,
            );
            if binding.name != "_"
                && let Operand::Place(Place { local, .. }) = got
            {
                self.bind(&binding.name, local);
            }
        }
        self.expr(&arm.body)
    }
}

#[cfg(test)]
#[path = "rings_tests.rs"]
mod tests;
