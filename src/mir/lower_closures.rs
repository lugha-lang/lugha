//! Lowering function values. Every function value's code takes an
//! environment first: a closure (`main.0`) its own, a counted object
//! holding copies of its captures that its body reads as fields (`_1.tag`);
//! a named function or generic instance none, through a wrapper
//! (`$ref.double`) that calls it. A call of a value passes the value's
//! environment, then its arguments.

use super::lower::{Lowerer, unit, unsupported};
use super::lower_expr::Value;
use super::{
    Aggregate, Body, Callee, Const, Local, Operand, Place, Projection, Rvalue, Terminator, Ty,
    Unsupported,
};
use crate::ast::{Closure, Expr};
use crate::check::Type;

impl<'a> Lowerer<'a> {
    /// A lowerer for a body this one's makes (a closure's, a wrapper's),
    /// counting down where this one does.
    pub(super) fn nested(&self) -> Lowerer<'a> {
        let mut inner = Lowerer::new(self.checked, (self.funs, self.externs), self.sources);
        inner.counts_down = self.counts_down;
        inner
    }
}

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
        self.tick();
        let value = self.block_value(block)?;
        self.keep_receivers(0);
        if let Some(value) = value {
            // A `()` function's last expression may have a value, which it
            // drops (`scope s { … }`'s `Result`): left in its own local,
            // where counting lets go of it.
            let value = match self.locals[0].ty {
                Ty::Unit => unit(),
                _ => value,
            };
            self.assign_local(Local(0), Rvalue::Use(value));
            self.terminate(Terminator::Return);
        }
        Ok(self.seal(name, params, mutable))
    }

    /// The body lowered so far, named `name`, counted.
    pub(super) fn seal(&mut self, name: &str, params: u32, mutable: Vec<Local>) -> Body {
        // An owning instance's kept parameters that hold counts are its own.
        let owned = (self.kept.iter().enumerate())
            .filter(|&(i, &k)| k && self.locals.get(i + 1).is_some_and(|l| l.counted))
            .map(|(i, _)| Local(i as u32 + 1))
            .collect();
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
            owned,
            env: std::mem::take(&mut self.captured),
            origin: super::Origin::Made,
        };
        super::unwind::renumber(&mut body);
        super::count::count(&mut body, self.checked);
        body
    }

    /// What `name` means here: a local, else one of a closure's captures.
    pub fn named(&self, name: &str) -> Option<Place> {
        if let Some(place) = self.alias(name) {
            return Some(place);
        }
        if let Some(local) = self.lookup(name) {
            return Some(Place::local(local));
        }
        let index = self.captured.iter().position(|(n, _)| n == name)?;
        Some(Place {
            local: Local(1),
            projection: vec![Projection::Capture {
                index: index as u32,
                name: name.to_string(),
            }],
        })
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
        let Type::Fun(params, ret) = self.checked_ty(expr) else {
            return Err(unsupported(
                "a function value of a non-function type",
                expr.span,
            ));
        };
        let name = super::lower_calls::body_name(&key, callable, &targs);
        let instance = (key, targs);
        if !self.called.contains(&instance) {
            self.called.push(instance);
        }
        let (wrapper, called) = (format!("$ref.{name}"), name.clone());
        let mut inner = self.nested();
        let ret = super::lower_types::convert(&self.concrete(&ret), expr.span)?.unwrap_or(Ty::Unit);
        inner.local(ret, None);
        inner.local(Ty::Env(None), None);
        let mut args = Vec::new();
        for ty in &params {
            let ty = inner.convert_value(&self.concrete(ty), expr.span)?;
            args.push(Operand::local(inner.local(ty, None)));
        }
        let (entry, next) = (inner.block(), inner.block());
        inner.current = Some(entry);
        inner.terminate(Terminator::Call {
            callee: Callee::Fn(name.clone()),
            args,
            dest: Local(0),
            next,
            mutable: Vec::new(),
        });
        inner.current = Some(next);
        inner.terminate(Terminator::Return);
        let mut body = inner.seal(&wrapper, params.len() as u32 + 1, Vec::new());
        body.origin = super::Origin::Ref(called);
        self.closures.push(body);
        Ok(Some(Operand::Const(Const::Fn(wrapper))))
    }

    /// A variant used as a value (`Shape.Circle`): a wrapper taking an
    /// environment and the payloads, giving the variant.
    pub fn variant_value(&mut self, expr: &Expr) -> Value {
        let (ty, variant) = self.checked.variant_values[&expr.id].clone();
        let ty = self.concrete(&ty);
        let variants = self.variants(&ty, expr.span)?;
        let index = (variants.iter().position(|(v, _)| *v == variant))
            .ok_or_else(|| unsupported("a variant of another type", expr.span))?;
        let wrapper = format!("$variant.{ty}.{variant}");
        let mut inner = self.nested();
        inner.local(self.convert_value(&ty, expr.span)?, None);
        inner.local(Ty::Env(None), None);
        let mut payloads = Vec::new();
        let mut boxed = Vec::new();
        for slot in &variants[index].1 {
            let slot_ty = inner.convert_value(slot, expr.span)?;
            payloads.push(Operand::local(inner.local(slot_ty, None)));
            boxed.push(self.boxed(&ty, slot));
        }
        let entry = inner.block();
        inner.enter(entry);
        let aggregate = Aggregate::Variant {
            name: ty.to_string(),
            variant: variant.clone(),
            index: index as u32,
            boxed,
        };
        let count = payloads.len() as u32 + 1;
        inner.assign_local(Local(0), Rvalue::Aggregate(aggregate, payloads));
        inner.terminate(Terminator::Return);
        let mut body = inner.seal(&wrapper, count, Vec::new());
        body.origin = super::Origin::Variant(ty.to_string(), variant.to_string());
        self.closures.push(body);
        Ok(Some(Operand::Const(Const::Fn(wrapper))))
    }

    /// `fun(x) = …`: its body, lowered now, and a value whose environment
    /// holds copies of what it mentions, in order of first mention.
    pub fn closure(&mut self, expr: &Expr, closure: &Closure) -> Value {
        self.closure_with(expr, closure, &[])
    }

    /// [`Self::closure`], capturing the names `hidden` too: a spawned
    /// call's arguments, evaluated by the spawner.
    pub fn closure_with(&mut self, expr: &Expr, closure: &Closure, hidden: &[String]) -> Value {
        let Type::Fun(params, ret) = self.checked_ty(expr) else {
            return Err(unsupported("a closure of a non-function type", expr.span));
        };
        let (within, n) = (self.name.clone(), self.closure_count);
        let name = format!("{within}.{n}");
        self.closure_count += 1;
        let mut inner = self.nested();
        inner.subst = self.subst.clone();
        inner.presets = self.presets.clone();
        inner.name = name.clone();
        inner.ret = self.concrete(&ret);
        let ret_ty = super::lower_types::convert(&inner.ret, expr.span)?.unwrap_or(Ty::Unit);
        inner.local(ret_ty.clone(), None);
        inner.local(Ty::Env(Some(name.clone())), None);
        let mut captures = Vec::new();
        let mut names = self
            .checked
            .captures
            .get(&expr.id)
            .cloned()
            .unwrap_or_default();
        names.extend(hidden.iter().cloned());
        for captured in &names {
            let Some(outer) = self.named(captured) else {
                return Err(unsupported(&format!("capturing `{captured}`"), expr.span));
            };
            let ty = match outer.projection.first() {
                Some(Projection::Capture { index, .. }) => self.captured[*index as usize].1.clone(),
                _ => self.locals[outer.local.0 as usize].ty.clone(),
            };
            inner.captured.push((captured.clone(), ty));
            captures.push(Operand::Place(outer));
        }
        let mut param_tys = Vec::new();
        for ((param, _), ty) in closure.params.iter().zip(&params) {
            let ty = inner.convert_value(&self.concrete(ty), param.span)?;
            param_tys.push(ty.clone());
            let local = inner.local(ty, Some(param.name.clone()));
            inner.bind(&param.name, local);
        }
        let fields = inner.captured.clone();
        let count = params.len() as u32 + 1;
        let mut body = inner.body_of(&closure.body, &name, count, Vec::new())?;
        body.origin = super::Origin::Closure(within, n);
        for instance in inner.called {
            if !self.called.contains(&instance) {
                self.called.push(instance);
            }
        }
        for table in inner.tables {
            if !self.tables.iter().any(|t| t.name == table.name) {
                self.tables.push(table);
            }
        }
        self.closures.append(&mut inner.closures);
        self.closures.push(body);
        let env = Rvalue::Aggregate(Aggregate::Env(name.clone(), fields), captures);
        let env = self.temp(Ty::Env(Some(name.clone())), env);
        let ty = Ty::Fun(param_tys, Box::new(ret_ty));
        Ok(Some(self.temp(ty, Rvalue::Closure(name, env))))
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
