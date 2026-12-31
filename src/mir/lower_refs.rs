//! `Ref` boxes and `Weak` handles: `Ref.new(v)`, `r.get()`, `r.set(v)`,
//! `r.update(f)`, `r.is(s)`, `Weak.new(r)` and `w.get()`, the whole API.
//! A box is shared and changed in place, so `set` is a statement on the
//! box, never a copy of it; `update(f)` is `r.set(f(r.get()))`.

use super::lower::{Lowerer, unit};
use super::lower_expr::Value;
use super::{Callee, Operand, Place, Rvalue, Statement, Terminator};
use crate::ast::{Expr, ExprKind};
use crate::check::Type;

impl Lowerer<'_> {
    /// `callee(args)` when it makes, reads or changes a box or a `Weak`;
    /// `None` for anything else.
    pub(super) fn box_call(&mut self, call: &Expr, callee: &Expr, args: &[Expr]) -> Option<Value> {
        let made = self.checked.callees.get(&call.id).map(String::as_str);
        match (made, args) {
            (Some(crate::check::REF_NEW), [v]) => {
                let ty = match self.value_ty(call) {
                    Ok(ty) => ty,
                    Err(e) => return Some(Err(e)),
                };
                return Some(self.expr(v).map(|value| {
                    value.map(|value| self.temp(ty, Rvalue::RefNew(value, call.span.start)))
                }));
            }
            (Some(crate::check::WEAK_NEW), [r]) => {
                return Some(self.box_rvalue(call, r, Rvalue::WeakNew));
            }
            _ => {}
        }
        let ExprKind::Field(base, name) = &callee.kind else {
            return None;
        };
        let base_ty = self.checked_ty(base);
        Some(match (&base_ty, name.name.as_str(), args) {
            (Type::Ref(_), "get", []) => self.box_rvalue(call, base, Rvalue::RefGet),
            (Type::Weak(_), "get", []) => self.box_rvalue(call, base, Rvalue::WeakGet),
            (Type::Ref(_), "is", [other]) => self.both(call, base, other),
            (Type::Ref(_), "set", [v]) => self.set(base, v),
            (Type::Ref(inner), "update", [f]) => self.update(base, inner, f),
            _ => return None,
        })
    }

    /// `make(x)`, an rvalue of one operand, as `call`'s value.
    fn box_rvalue(&mut self, call: &Expr, x: &Expr, make: fn(Operand) -> Rvalue) -> Value {
        let ty = self.value_ty(call)?;
        let Some(value) = self.expr(x)? else {
            return Ok(None);
        };
        Ok(Some(self.temp(ty, make(value))))
    }

    /// `r.is(s)`: whether both are the same box.
    fn both(&mut self, call: &Expr, r: &Expr, s: &Expr) -> Value {
        let Some(a) = self.expr(r)? else {
            return Ok(None);
        };
        let a = self.settle(a, &[s], self.value_ty(r)?);
        let Some(b) = self.expr(s)? else {
            return Ok(None);
        };
        let ty = self.value_ty(call)?;
        Ok(Some(self.temp(ty, Rvalue::Same(a, b))))
    }

    /// The box `r` evaluates to, in a place, settled before `later`.
    fn box_place(
        &mut self,
        r: &Expr,
        later: &[&Expr],
    ) -> Result<Option<Place>, super::Unsupported> {
        let Some(value) = self.expr(r)? else {
            return Ok(None);
        };
        let ty = self.value_ty(r)?;
        let value = self.settle(value, later, ty);
        self.held_place(value, r).map(Some)
    }

    /// `r.set(v)`: the box holds `v` now.
    fn set(&mut self, r: &Expr, v: &Expr) -> Value {
        let Some(at) = self.box_place(r, &[v])? else {
            return Ok(None);
        };
        let Some(value) = self.expr(v)? else {
            return Ok(None);
        };
        self.statement(Statement::Set(at, value));
        Ok(Some(unit()))
    }

    /// `r.update(f)`: `r.set(f(r.get()))`.
    fn update(&mut self, r: &Expr, inner: &Type, f: &Expr) -> Value {
        let Some(at) = self.box_place(r, &[f])? else {
            return Ok(None);
        };
        let Some(fun) = self.expr(f)? else {
            return Ok(None);
        };
        let fun_ty = self.value_ty(f)?;
        let fun = match self.temp(fun_ty, Rvalue::Use(fun)) {
            Operand::Place(place) => place,
            _ => unreachable!("a temporary is a place"),
        };
        let inner = self.convert_value(inner, f.span)?;
        let old = self.temp(inner.clone(), Rvalue::RefGet(Operand::Place(at.clone())));
        let new = self.local(inner, None);
        self.fixed.insert(new);
        let next = self.block();
        self.terminate(Terminator::Call {
            callee: Callee::Value(fun),
            args: vec![old],
            dest: new,
            next,
            mutable: Vec::new(),
        });
        self.enter(next);
        self.statement(Statement::Set(at, Operand::local(new)));
        Ok(Some(unit()))
    }
}

#[cfg(test)]
#[path = "refs_tests.rs"]
mod tests;
