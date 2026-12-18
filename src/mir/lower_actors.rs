//! Lowering actors. An actor's state is its struct, and its methods the
//! state's methods, lowered as any. `s.spawn(Counter { … })` hands the
//! runtime the state, built here; `s.spawn(Counter.new(…))` hands it a
//! closure of the call, its arguments evaluated here, which the actor's
//! own task runs first. A method call on a handle is a message: the
//! runtime queues the method's body and its arguments for the actor, and
//! the caller waits for the result when the method has one. `stop` is a
//! message too; `is` compares handles.

use super::lower::{Lowerer, unit};
use super::lower_expr::Value;
use super::{Op, Rvalue, Ty};
use crate::ast::{Expr, ExprKind, Item, PassMode, spawned_call};
use crate::check::{Type, qualify};

/// How many messages may wait for an actor declared without `mailbox n`.
const DEFAULT_MAILBOX: u64 = 1024;

impl Lowerer<'_> {
    /// `s.spawn(state)` for the actor `key`: its handle.
    pub(super) fn spawn_actor(
        &mut self,
        expr: &Expr,
        scope: &Expr,
        closure: &Expr,
        key: &str,
    ) -> Value {
        let Some(s) = self.expr(scope)? else {
            return Ok(None);
        };
        let made = spawned_call(closure);
        let build = matches!(made.kind, ExprKind::Call(..));
        let state = match build {
            true => self.spawned_closure(closure)?,
            false => self.expr(made)?,
        };
        let Some(state) = state else {
            return Ok(None);
        };
        let op = Op::ActorSpawn {
            name: super::lower_types::actor_name(key).to_string(),
            mailbox: self.mailbox(key),
            build,
        };
        // An actor's loop is a task of the scope.
        self.report_failures();
        let ty = self.value_ty(expr)?;
        Ok(Some(self.rt(op, vec![s, state], ty, expr.span.start)))
    }

    /// The mailbox size actor `key` was declared with.
    fn mailbox(&self, key: &str) -> u64 {
        for module in self.sources {
            let Some(program) = &module.program else {
                continue;
            };
            for item in &program.items {
                if let Item::Struct(s) = item
                    && qualify(&module.path, &s.name.name) == key
                {
                    let given = s.mailbox.as_deref().and_then(crate::check::mailbox_size);
                    return given.unwrap_or(DEFAULT_MAILBOX);
                }
            }
        }
        DEFAULT_MAILBOX
    }

    /// `h.name(args)` on a handle: a message, or `stop` or `is`.
    pub(super) fn actor_method(
        &mut self,
        call: &Expr,
        base: &Expr,
        name: &str,
        args: &[Expr],
    ) -> Value {
        let at = self.place_text(call.span.start);
        let args: Vec<&Expr> = args.iter().collect();
        let Some(handle) = self.expr(base)? else {
            return Ok(None);
        };
        let ty = self.value_ty(base)?;
        match name {
            "stop" => {
                let dest = self.local(Ty::Unit, None);
                self.rt_into(Op::ActorStop { at }, vec![handle], dest, call.span.start);
                return Ok(Some(unit()));
            }
            "is" => {
                let handle = self.settle(handle, &args, ty);
                let Some(other) = self.expr(args[0])? else {
                    return Ok(None);
                };
                return Ok(Some(self.temp(Ty::Bool, Rvalue::Same(handle, other))));
            }
            _ => {}
        }
        let Type::Actor(actor, targs) = self.checked_ty(base) else {
            unreachable!("checked: a message's receiver is a handle")
        };
        let targs: Vec<Type> = targs.iter().map(|t| self.concrete(t)).collect();
        let (key, targs) = match self.checked.callees.get(&call.id).cloned() {
            Some(key) => (key, targs),
            // Through a bound (`T: Store` at the actor): the state's item,
            // the block's method or the interface's default.
            None => {
                let missing = || {
                    super::lower::unsupported("a message to a method an interface gives", call.span)
                };
                let (interface, iargs) =
                    (self.checked.nominal_calls.get(&call.id).cloned()).ok_or_else(missing)?;
                let iargs: Vec<Type> = iargs.iter().map(|t| self.concrete(t)).collect();
                let state = Type::Struct(actor, targs);
                self.item_of(&state, &interface, &iargs, name)
                    .ok_or_else(missing)?
            }
        };
        let callable = &self.funs[&key];
        let body = super::lower_calls::body_name(&key, callable, &targs);
        let mutates = callable.decl.receiver.as_ref().is_some_and(|r| r.mutable);
        if callable
            .decl
            .params
            .iter()
            .any(|p| matches!(p.mode, Some((PassMode::Mut, _))))
        {
            unreachable!("checked: a message has no `mut` parameter")
        }
        let instance = (key, targs);
        if !self.called.contains(&instance) {
            self.called.push(instance);
        }
        let handle = self.settle(handle, &args, ty);
        let mut operands = vec![handle];
        for (i, arg) in args.iter().enumerate() {
            let ty = self.value_ty(arg)?;
            let Some(value) = self.expr(arg)? else {
                return Ok(None);
            };
            operands.push(self.settle(value, &args[i + 1..], ty));
        }
        let result = self.value_ty(call)?;
        let op = Op::Message {
            body,
            waits: result != Ty::Unit,
            mutates,
            at,
        };
        if result == Ty::Unit {
            let dest = self.local(Ty::Unit, None);
            self.rt_into(op, operands, dest, call.span.start);
            return Ok(Some(unit()));
        }
        Ok(Some(self.rt(op, operands, result, call.span.start)))
    }
}
