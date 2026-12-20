//! Calls of C functions: a call the MIR names by the extern's key, its
//! written arguments by the checker's plan. An `out` or `mut` argument,
//! and a `mut` array, lends its place, which compiled code writes C's
//! slot back into; every other argument is a value. Compiled code
//! converts each value, lays out callbacks and passes structs as the
//! default build does; the interpreter runs no C, so a program calling C
//! needs the system.

use std::collections::HashMap;

use super::lower::Lowerer;
use super::lower_expr::Value;
use super::{BinOp, Callee, Operand, Rvalue, Ty, UnOp};
use crate::ast::{Expr, ExprKind, ExternDecl, Item, PassMode};
use crate::check::{CParam, Unit, qualify};

/// Every module's `extern fun`, by key.
pub(super) fn externs<'a>(units: &'a [Unit]) -> HashMap<String, &'a ExternDecl> {
    let mut found = HashMap::new();
    for unit in units {
        for item in &unit.program.items {
            if let Item::Extern(e) = item {
                found.insert(qualify(unit.path, &e.name.name), e);
            }
        }
    }
    found
}

/// The kinds of an extern's written parameters, by its `plan`: `data` and
/// `release` are lughac's, never written.
pub fn written_kinds(plan: Option<&Vec<CParam>>, written: usize) -> Vec<CParam> {
    match plan {
        Some(plan) => (plan.iter())
            .filter(|c| !matches!(c, CParam::Data | CParam::Release))
            .cloned()
            .collect(),
        None => vec![CParam::Value; written],
    }
}

impl Lowerer<'_> {
    /// A call of the C function `key` with `args`, as written.
    pub(super) fn extern_call(&mut self, call: &Expr, key: String, args: &[Expr]) -> Value {
        let all: Vec<&Expr> = args.iter().collect();
        let mut operands: Vec<Operand> = Vec::new();
        let mut mutable = Vec::new();
        // An `out` or `mut` parameter lends its place, which C's slot
        // is written back into.
        let kinds = written_kinds(self.checked.c_params.get(&key), args.len());
        for (i, (arg, kind)) in args.iter().zip(&kinds).enumerate() {
            let lends = matches!(
                kind,
                CParam::Pointer(PassMode::Out | PassMode::Mut) | CParam::Elements { mutable: true }
            );
            let arg = match &arg.kind {
                ExprKind::Pass(_, inner) => &**inner,
                _ => arg,
            };
            if lends {
                let Some(place) = self.place_of(arg)? else {
                    return Ok(None);
                };
                mutable.push(i as u32);
                operands.push(Operand::Place(place));
                continue;
            }
            let ty = self.value_ty(arg)?;
            let Some(value) = self.expr(arg)? else {
                return Ok(None);
            };
            operands.push(self.settle(value, &all[i + 1..], ty));
        }
        let at = args.iter().map(|a| a.span.start).collect();
        self.finish_call(call, Callee::Extern { key, at }, operands, mutable)
    }

    /// `a == b` or `a != b` on C handles: whether both are one pointer.
    pub(super) fn same_handle(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr) -> Value {
        let Some(a) = self.expr(lhs)? else {
            return Ok(None);
        };
        let a = self.settle(a, &[rhs], self.value_ty(lhs)?);
        let Some(b) = self.expr(rhs)? else {
            return Ok(None);
        };
        let same = self.temp(Ty::Bool, Rvalue::Same(a, b));
        Ok(Some(match op {
            BinOp::Ne => self.temp(Ty::Bool, Rvalue::Unary(UnOp::Not, Ty::Bool, same, 0)),
            _ => same,
        }))
    }

    /// `derive.address(h)` in a `for handle` block: the handle's address.
    pub(super) fn derive_address(&mut self, call: &Expr, handle: &Expr) -> Value {
        let ty = self.value_ty(call)?;
        let Some(value) = self.expr(handle)? else {
            return Ok(None);
        };
        Ok(Some(self.temp(ty, Rvalue::Address(value))))
    }
}

#[cfg(test)]
#[path = "externs_tests.rs"]
mod tests;
