//! Lowering the operators the built-in ones don't cover, as codegen does:
//! `==` on a struct, enum, tuple, `Option` or array calls the type's `eq`,
//! and `<` on a struct, enum or tuple its `cmp`, each its own `impl` block's
//! or the covering derive block's; an arithmetic operator on a program
//! type, or on a built-in type whose block the checker chose, calls that
//! block's method; `+` on arrays joins them; `()` equals `()`, and is neither less nor
//! greater.

use super::lower::{Lowerer, unsupported};
use super::lower_calls::body_name;
use super::lower_expr::Value;
use super::{BinOp, Callee, Const, IntTy, Operand, Rvalue, Terminator, Ty, UnOp};
use crate::ast::Expr;
use crate::check::{EQ, ORD, ORDERING, Type};

/// The 64-bit signed integer, which `derive.order`'s pairs give.
pub(super) const I64: Ty = Ty::Int(IntTy {
    bits: 64,
    signed: true,
});

impl Lowerer<'_> {
    /// `lhs op rhs` when `lhs`'s type has no built-in `op`, or its block
    /// was chosen; `None` for the built-in operators.
    pub fn operator(&mut self, expr: &Expr, op: BinOp, lhs: &Expr, rhs: &Expr) -> Option<Value> {
        let ty = self.checked_ty(lhs);
        let program = matches!(ty, Type::Struct(..) | Type::Enum(..));
        match op {
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
                if ty == Type::Unit =>
            {
                Some(self.unit_equal(op, lhs, rhs))
            }
            BinOp::Eq | BinOp::Ne if matches!(ty, Type::Handle(_)) => {
                Some(self.same_handle(op, lhs, rhs))
            }
            BinOp::Eq | BinOp::Ne if program || matches!(ty, Type::Option(_) | Type::Array(_)) => {
                Some(self.equality(expr, op == BinOp::Ne, &ty, lhs, rhs))
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge if program => {
                Some(self.ordering(expr, op, &ty, lhs, rhs))
            }
            BinOp::Add if matches!(ty, Type::Array(_)) => Some(self.join(lhs, rhs)),
            _ => self.block_operator(expr, method(op)?, lhs, Some(rhs)),
        }
    }

    /// `lhs` and `rhs` through the operator block method `name` the
    /// checker chose at `expr`; `None` where there is none.
    pub fn block_operator(
        &mut self,
        expr: &Expr,
        name: &str,
        lhs: &Expr,
        rhs: Option<&Expr>,
    ) -> Option<Value> {
        let ty = self.checked_ty(lhs);
        let (key, targs) = match self.operator_target(expr, &ty, name)? {
            Ok(target) => target,
            Err(e) => return Some(Err(e)),
        };
        let args: Vec<Expr> = rhs.into_iter().cloned().collect();
        Some(self.call_instance(expr, key, targs, Some(lhs), &args))
    }

    /// The instance of `ty`'s operator block method `name` the checker
    /// chose at `at`: a built-in type's block where one exists there, else
    /// a program type's own block.
    pub(super) fn operator_target(
        &self,
        at: &Expr,
        ty: &Type,
        name: &str,
    ) -> Option<Result<(String, Vec<Type>), super::Unsupported>> {
        if let Some(interface) = self.checked.derived.get(&at.id)
            && crate::check::operator_interface(name).is_some()
            && let Some(target) = self.block_item(at, interface, ty, name)
        {
            return Some(Ok((target.key, target.args)));
        }
        let (Type::Struct(owner, targs) | Type::Enum(owner, targs)) = ty else {
            return None;
        };
        let key = format!("{owner}.{}", self.impl_method(at, ty, name));
        if !self.funs.contains_key(&key) {
            return Some(Err(unsupported(
                "an operator of another module's type",
                at.span,
            )));
        }
        Some(Ok((key, targs.clone())))
    }

    /// `a == b` or `a != b` through `ty`'s `eq`.
    fn equality(&mut self, expr: &Expr, negate: bool, ty: &Type, lhs: &Expr, rhs: &Expr) -> Value {
        let (key, targs) = self.derived_item(ty, EQ, "eq", expr)?;
        let Some(equal) =
            self.call_instance(expr, key, targs, Some(lhs), std::slice::from_ref(rhs))?
        else {
            return Ok(None);
        };
        if !negate {
            return Ok(Some(equal));
        }
        Ok(Some(self.temp(
            Ty::Bool,
            Rvalue::Unary(UnOp::Not, Ty::Bool, equal, 0),
        )))
    }

    /// `a < b` and kin: `ty`'s `cmp`, then a switch on the `Ordering`.
    fn ordering(&mut self, expr: &Expr, op: BinOp, ty: &Type, lhs: &Expr, rhs: &Expr) -> Value {
        let (key, targs) = self.derived_item(ty, ORD, "cmp", expr)?;
        let operand_ty = self.value_ty(lhs)?;
        let Some(a) = self.expr(lhs)? else {
            return Ok(None);
        };
        let a = self.settle(a, &[rhs], operand_ty);
        let Some(b) = self.expr(rhs)? else {
            return Ok(None);
        };
        let ordering = Ty::Enum(ORDERING.to_string());
        let order = self.call_body(key, targs, vec![a, b], ordering);
        let Operand::Place(order) = order else {
            unreachable!("a call's result is a local")
        };
        // `Ordering` declares `Less`, `Equal`, `Greater`.
        let wanted: &[(u32, &str)] = match op {
            BinOp::Lt => &[(0, "Less")],
            BinOp::Le => &[(0, "Less"), (1, "Equal")],
            BinOp::Gt => &[(2, "Greater")],
            _ => &[(2, "Greater"), (1, "Equal")],
        };
        let (yes, no, join) = (self.block(), self.block(), self.block());
        self.terminate(Terminator::SwitchVariant {
            place: order,
            targets: (wanted.iter())
                .map(|(i, name)| (*i, name.to_string(), yes))
                .collect(),
            otherwise: no,
        });
        let result = self.local(Ty::Bool, None);
        for (block, value) in [(yes, true), (no, false)] {
            self.enter(block);
            self.assign_local(result, Rvalue::Use(Operand::Const(Const::Bool(value))));
            self.goto(join);
        }
        self.enter(join);
        Ok(Some(Operand::local(result)))
    }

    /// `ty`'s method `name` of interface `interface`: its own block's, else
    /// the covering derive block's instance.
    pub(super) fn derived_item(
        &self,
        ty: &Type,
        interface: &str,
        name: &str,
        at: &Expr,
    ) -> Result<(String, Vec<Type>), super::Unsupported> {
        let found = match ty {
            Type::Struct(owner, targs) | Type::Enum(owner, targs)
                if self.checked.derives.has_own(owner, name) =>
            {
                let entry =
                    crate::check::find_impl(&self.checked.impls, owner, targs, interface, &[]);
                let method = entry.map_or(name.to_string(), |e| e.method(name));
                Some((format!("{owner}.{method}"), targs.clone()))
            }
            _ => (self.checked.derives.target(interface, name, ty, |_| false))
                .map(|t| (t.key, t.args)),
        };
        match found {
            Some((key, targs)) if self.funs.contains_key(&key) => Ok((key, targs)),
            _ => Err(unsupported(&format!("`{name}` of `{ty}`"), at.span)),
        }
    }

    /// `() == ()` and `() < ()`: both sides run, and the answer is known,
    /// `()` being equal to itself.
    fn unit_equal(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr) -> Value {
        if self.expr(lhs)?.is_none() || self.expr(rhs)?.is_none() {
            return Ok(None);
        }
        let holds = matches!(op, BinOp::Eq | BinOp::Le | BinOp::Ge);
        Ok(Some(Operand::Const(Const::Bool(holds))))
    }

    /// `xs + ys`: a new array of both arrays' items.
    fn join(&mut self, lhs: &Expr, rhs: &Expr) -> Value {
        let ty = self.value_ty(lhs)?;
        let Some(a) = self.expr(lhs)? else {
            return Ok(None);
        };
        let a = self.settle(a, &[rhs], ty.clone());
        let Some(b) = self.expr(rhs)? else {
            return Ok(None);
        };
        Ok(Some(self.temp(ty, Rvalue::Concat(a, b))))
    }

    /// A call of `key`'s instance at `targs` with `args`, its result of
    /// type `ty` in a new local.
    pub(super) fn call_body(
        &mut self,
        key: String,
        targs: Vec<Type>,
        args: Vec<Operand>,
        ty: Ty,
    ) -> Operand {
        let name = body_name(&key, &self.funs[&key], &targs);
        let instance = (key, targs);
        if !self.called.contains(&instance) {
            self.called.push(instance);
        }
        let dest = self.local(ty, None);
        // A call's result is written once, by the call.
        self.fixed.insert(dest);
        let next = self.block();
        self.terminate(Terminator::Call {
            callee: Callee::Fn(name),
            args,
            dest,
            next,
            mutable: Vec::new(),
        });
        self.enter(next);
        Operand::local(dest)
    }

    /// `place op= value` through `place`'s type's operator block, as
    /// `place = place.op(value)`; `None` when the type has none.
    pub(super) fn compound_operator(
        &mut self,
        op: BinOp,
        place: &Expr,
        value: &Expr,
    ) -> Option<Result<(), super::Unsupported>> {
        let ty = self.checked_ty(place);
        // A copy standing for `g[i]` finds the method `g[i] op= v` keyed.
        let at = match self.hidden.rekeyed.get(&place.id) {
            Some(id) => place.with_id(*id),
            None => place.clone(),
        };
        let (key, targs) = match self.operator_target(&at, &ty, method(op)?)? {
            Ok(target) => target,
            Err(e) => return Some(Err(e)),
        };
        Some((|| {
            let Some(value) = self.expr(value)? else {
                return Ok(());
            };
            let Some(target) = self.place_of(place)? else {
                return Ok(());
            };
            let result_ty = self.value_ty(place)?;
            let current = Operand::Place(target.clone());
            let result = self.call_body(key, targs, vec![current, value], result_ty);
            self.assign(target, Rvalue::Use(result));
            Ok(())
        })())
    }
}

/// The operator interfaces' item for `op`, if it has one.
fn method(op: BinOp) -> Option<&'static str> {
    Some(match op {
        BinOp::Add => "add",
        BinOp::Sub => "sub",
        BinOp::Mul => "mul",
        BinOp::Div => "div",
        BinOp::Rem => "rem",
        _ => return None,
    })
}

#[cfg(test)]
#[path = "operators_tests.rs"]
mod tests;
