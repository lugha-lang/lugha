//! Lowering function values: a named function or a generic instance used
//! as a value is a constant naming its body (`const double`); a closure is
//! a body of its own (`main.0`) whose first parameters are its captures,
//! made by a `closure` rvalue that copies them; and a call of a value
//! calls the body it names, its captures first.

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::{Body, Callee, Const, Local, Operand, Rvalue, Terminator, Ty, Unsupported};
use crate::ast::{Closure, Expr};
use crate::check::Type;

impl Lowerer<'_> {
    /// The body named `name` of `block`, its parameters already declared.
    pub(super) fn body_of(
        &mut self,
        block: &crate::ast::Block,
        name: &str,
        params: u32,
        mutable: Vec<Local>,
    ) -> Result<Body, Unsupported> {
        let entry = self.block();
        self.current = Some(entry);
        if let Some(value) = self.block_value(block)? {
            self.assign_local(Local(0), Rvalue::Use(value));
            self.terminate(Terminator::Return);
        }
        let locals = std::mem::take(&mut self.locals);
        // A call's return address and saved registers, then its locals.
        let frame_bytes = 32 + locals.iter().map(|l| self.bytes(&l.ty)).sum::<u64>();
        let mut body = Body {
            name: name.to_string(),
            params,
            locals,
            blocks: self.finish(),
            frame_bytes,
            mutable,
        };
        super::unwind::renumber(&mut body);
        super::count::count(&mut body, self.checked);
        Ok(body)
    }

    /// A function used as a value: the checker named it.
    pub fn function_value(&mut self, expr: &Expr) -> Value {
        let key = self.checked.callees[&expr.id].clone();
        let Some(callable) = self.funs.get(&key) else {
            return Err(unsupported(&format!("`{key}` as a value"), expr.span));
        };
        let targs: Vec<Type> = (self.checked.instances.get(&expr.id))
            .map(|a| a.iter().map(|t| self.concrete(t)).collect())
            .unwrap_or_default();
        if targs.len() != callable.block.len() + callable.decl.type_params.len() {
            return Err(unsupported("a generic function's value", expr.span));
        }
        let name = super::lower_calls::body_name(&key, callable, &targs);
        let instance = (key, targs);
        if !self.called.contains(&instance) {
            self.called.push(instance);
        }
        Ok(Some(Operand::Const(Const::Fn(name))))
    }

    /// `fun(x) = …`: its body, lowered now, and a value capturing copies
    /// of the locals it mentions, in order of first mention.
    pub fn closure(&mut self, expr: &Expr, closure: &Closure) -> Value {
        let Type::Fun(params, ret) = self.checked_ty(expr) else {
            return Err(unsupported("a closure of a non-function type", expr.span));
        };
        let name = format!("{}.{}", self.name, self.closure_count);
        self.closure_count += 1;
        let mut inner = Lowerer::new(self.checked, self.funs);
        inner.subst = self.subst.clone();
        inner.name = name.clone();
        inner.ret = self.concrete(&ret);
        let ret_ty = super::lower::convert(&inner.ret, expr.span)?.unwrap_or(Ty::Unit);
        inner.local(ret_ty.clone(), None);
        let mut captures = Vec::new();
        let names = self
            .checked
            .captures
            .get(&expr.id)
            .cloned()
            .unwrap_or_default();
        for captured in &names {
            let Some(outer) = self.lookup(captured) else {
                return Err(unsupported(&format!("capturing `{captured}`"), expr.span));
            };
            let ty = self.locals[outer.0 as usize].ty.clone();
            let local = inner.local(ty, Some(captured.clone()));
            inner.bind(captured, local);
            captures.push(Operand::local(outer));
        }
        let mut param_tys = Vec::new();
        for ((param, _), ty) in closure.params.iter().zip(&params) {
            let ty = inner.convert_value(&self.concrete(ty), param.span)?;
            param_tys.push(ty.clone());
            let local = inner.local(ty, Some(param.name.clone()));
            inner.bind(&param.name, local);
        }
        let count = (names.len() + params.len()) as u32;
        let body = inner.body_of(&closure.body, &name, count, Vec::new())?;
        for instance in inner.called {
            if !self.called.contains(&instance) {
                self.called.push(instance);
            }
        }
        self.closures.append(&mut inner.closures);
        self.closures.push(body);
        let ty = Ty::Fun(param_tys, Box::new(ret_ty));
        Ok(Some(self.temp(ty, Rvalue::Closure(name, captures))))
    }

    /// `f(args)` where `f` is a value of function type.
    pub fn call_value(&mut self, call: &Expr, callee: &Expr, args: &[Expr]) -> Value {
        let Some(value) = self.expr(callee)? else {
            return Ok(None);
        };
        let later: Vec<&Expr> = args.iter().collect();
        let ty = self.value_ty(callee)?;
        let place = match self.settle(value, &later, ty.clone()) {
            Operand::Place(place) => place,
            other => match self.temp(ty, Rvalue::Use(other)) {
                Operand::Place(place) => place,
                _ => unreachable!("a temporary is a place"),
            },
        };
        let mut operands = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let ty = self.value_ty(arg)?;
            let Some(value) = self.expr(arg)? else {
                return Ok(None);
            };
            operands.push(self.settle(value, &later[i + 1..], ty));
        }
        self.finish_call(call, Callee::Value(place), operands, Vec::new())
    }
}

#[cfg(test)]
#[path = "closures_tests.rs"]
mod tests;
