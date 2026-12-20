//! The bodies the MIR makes to bridge values to what they stand in for,
//! as compiled code does:
//! - a function value in an interface value: its table's `call`
//!   (`call@fun(i64): i64`) calls the pair the box holds;
//! - an actor's handle in an interface value: each slot (`send
//!   Tally.add@Counter`) sends the message a direct call would, running
//!   the state's item inside the actor;
//! - a struct or enum implementing `fun(…)` where a function is expected:
//!   a closure (`Scale as fun(i64): i64`) whose environment holds the value
//!   and whose code calls its `call`.
//!
//! Each name holds a character a program's names can't, so none collides.

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::{
    Aggregate, Callee, Local, Op, Operand, Place, Projection, Rvalue, Terminator, Ty, Unsupported,
};
use crate::ast::Expr;
use crate::check::{InterfaceMethod, Type};
use crate::span::Span;

impl Lowerer<'_> {
    /// The slot `call` of function type `ty`'s table: a body taking the
    /// function value and the arguments, calling it.
    pub(super) fn fun_call_slot(&mut self, ty: &Type, at: Span) -> Result<String, Unsupported> {
        let name = format!("call@{ty}");
        if self.closures.iter().any(|b| b.name == name) {
            return Ok(name);
        }
        let Ty::Fun(params, ret) = self.convert_value(ty, at)? else {
            unreachable!("a function type is a function value")
        };
        let mut inner = Lowerer::new(self.checked, (self.funs, self.externs), self.sources);
        inner.local(*ret.clone(), None);
        let f = inner.local(Ty::Fun(params.clone(), ret), None);
        let args = (params.into_iter())
            .map(|p| Operand::local(inner.local(p, None)))
            .collect::<Vec<_>>();
        let count = args.len() as u32 + 1;
        inner.call_and_return(Callee::Value(Place::local(f)), args);
        let body = inner.seal(&name, count, Vec::new());
        self.closures.push(body);
        Ok(name)
    }

    /// The slot `m` of actor handle type `ty`'s table: a body taking the
    /// handle and the arguments, sending the message that runs `run` on the
    /// actor's state; it waits for the result when `m` gives one.
    pub(super) fn send_slot(
        &mut self,
        ty: &Type,
        m: &InterfaceMethod,
        run: String,
        at: Span,
    ) -> Result<String, Unsupported> {
        let name = format!("send {run}");
        if self.closures.iter().any(|b| b.name == name) {
            return Ok(name);
        }
        let handle = self.convert_value(ty, at)?;
        let ret = super::lower_types::convert(&self.concrete(&m.ret), at)?.unwrap_or(Ty::Unit);
        let mut inner = Lowerer::new(self.checked, (self.funs, self.externs), self.sources);
        inner.local(ret.clone(), None);
        let mut args = vec![Operand::local(inner.local(handle, None))];
        for p in &m.params {
            let p = inner.convert_value(&self.concrete(p), at)?;
            args.push(Operand::local(inner.local(p, None)));
        }
        let count = args.len() as u32;
        let op = Op::Message {
            body: run,
            waits: ret != Ty::Unit,
            mutates: m.mutable,
            at: self.place_text(at.start),
        };
        inner.call_and_return(Callee::Runtime(op, at.start), args);
        // A `mut self` slot is lent the handle, which a message leaves as
        // it was.
        let mutable = if m.mutable {
            vec![Local(1)]
        } else {
            Vec::new()
        };
        let body = inner.seal(&name, count, mutable);
        self.closures.push(body);
        Ok(name)
    }

    /// `expr`, of a struct or enum type implementing function type `to`,
    /// as a function value: a closure holding it, whose code calls `call`.
    pub(super) fn callable_value(&mut self, expr: &Expr, to: &Type) -> Value {
        let ty = self.checked_ty(expr);
        let Type::Fun(params, ret) = to else {
            unreachable!("checked: converted to a function type")
        };
        let key = crate::check::fun_interface_key(params.len());
        let mut owner_args = params.clone();
        owner_args.push((**ret).clone());
        let Some((target, targs)) = self.item_of(&ty, &key, &owner_args, "call") else {
            return Err(unsupported(&format!("`{ty}` as `{to}`"), expr.span));
        };
        let callable = &self.funs[&target];
        let run = super::lower_calls::body_name(&target, callable, &targs);
        let instance = (target, targs);
        if !self.called.contains(&instance) {
            self.called.push(instance);
        }
        let Some(value) = self.plain(expr)? else {
            return Ok(None);
        };
        let held = self.convert_value(&ty, expr.span)?;
        let fun = self.convert_value(to, expr.span)?;
        let Ty::Fun(param_tys, ret_ty) = fun.clone() else {
            unreachable!("a function type is a function value")
        };
        let name = format!("{ty} as {to}");
        if !self.closures.iter().any(|b| b.name == name) {
            let mut inner = Lowerer::new(self.checked, (self.funs, self.externs), self.sources);
            inner.local(*ret_ty, None);
            let env = inner.local(Ty::Env(Some(name.clone())), None);
            inner.captured.push(("self".into(), held.clone()));
            let this = Place {
                local: env,
                projection: vec![Projection::Capture {
                    index: 0,
                    name: "self".into(),
                }],
            };
            let mut args = vec![Operand::Place(this)];
            for p in param_tys {
                args.push(Operand::local(inner.local(p, None)));
            }
            let count = args.len() as u32;
            inner.call_and_return(Callee::Fn(run), args);
            let body = inner.seal(&name, count, Vec::new());
            self.closures.push(body);
        }
        let env = Rvalue::Aggregate(
            Aggregate::Env(name.clone(), vec![("self".into(), held)]),
            vec![value],
        );
        let env = self.temp(Ty::Env(Some(name.clone())), env);
        Ok(Some(self.temp(fun, Rvalue::Closure(name, env))))
    }

    /// `expr`, which the checker converts to `to`: boxed as an interface
    /// value, or, of a struct or enum implementing `fun(…)`, made a
    /// function value.
    pub(super) fn converted_to(&mut self, expr: &Expr, to: &Type) -> Value {
        match to {
            Type::Interface(..) => self.converted(expr, to),
            Type::Fun(..)
                if matches!(
                    self.checked.types[expr.id.0 as usize],
                    Type::Struct(..) | Type::Enum(..)
                ) =>
            {
                self.callable_value(expr, to)
            }
            _ => self.plain(expr),
        }
    }

    /// Whether a call of `callee` is `callee.call(…)`: a struct, enum or
    /// interface value with a function interface's `call`.
    pub(super) fn called_through_call(&self, callee: &Expr) -> bool {
        matches!(
            self.checked_ty(callee),
            Type::Struct(..) | Type::Enum(..) | Type::Interface(..)
        )
    }

    /// Whether `callee` is a function value: any function of its type, or
    /// one function's own type, called through its pair alike.
    pub(super) fn is_function_value(&self, callee: &Expr) -> bool {
        matches!(self.checked_ty(callee), Type::Fun(..) | Type::Own(_))
    }

    /// Ends a fresh body: a call of `callee` with `args` into `_0`, then
    /// `return`.
    fn call_and_return(&mut self, callee: Callee, args: Vec<Operand>) {
        let (entry, next) = (self.block(), self.block());
        self.current = Some(entry);
        self.terminate(Terminator::Call {
            callee,
            args,
            dest: Local(0),
            next,
            mutable: Vec::new(),
        });
        self.current = Some(next);
        self.terminate(Terminator::Return);
    }
}

#[cfg(test)]
#[path = "wrappers_tests.rs"]
mod tests;
