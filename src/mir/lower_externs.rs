//! Calls of C functions: an `extern fun` taking and giving plain values
//! (numbers, `bool`, strings, handles and `Option`s of them, C's own
//! integers) is a call the MIR names by the extern's key. Compiled code
//! converts each value as the default build does; the interpreter runs
//! no C, so a program calling C needs the system.

use std::collections::HashMap;

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::{BinOp, Callee, Operand, Rvalue, Ty, UnOp};
use crate::ast::{Expr, ExternDecl, Item};
use crate::check::{Type, Unit, qualify};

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

impl Lowerer<'_> {
    /// A call of the C function `key` with `args`.
    pub(super) fn extern_call(&mut self, call: &Expr, key: String, args: &[Expr]) -> Value {
        let decl = self.externs[&key];
        let what = |how: &str| unsupported(&format!("a C function {how}"), call.span);
        if decl.blocking.is_some() {
            return Err(what("run on a helper thread (`blocking`)"));
        }
        if self.checked.c_params.contains_key(&key) {
            return Err(what("taking callbacks, pointers or arrays"));
        }
        // An `extern struct` crosses by C's own rules for the target.
        let call_ty = self.checked_ty(call);
        let arg_tys: Vec<Type> = args.iter().map(|a| self.checked_ty(a)).collect();
        if arg_tys
            .iter()
            .chain([&call_ty])
            .any(|t| matches!(t, Type::Struct(..)))
        {
            return Err(what("taking or giving a struct"));
        }
        let all: Vec<&Expr> = args.iter().collect();
        let mut operands: Vec<Operand> = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let ty = self.value_ty(arg)?;
            let Some(value) = self.expr(arg)? else {
                return Ok(None);
            };
            operands.push(self.settle(value, &all[i + 1..], ty));
        }
        let at = args.iter().map(|a| a.span.start).collect();
        self.finish_call(call, Callee::Extern { key, at }, operands, Vec::new())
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
