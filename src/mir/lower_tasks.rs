//! Lowering scopes and tasks. Everything that may pause a task is a call
//! of the runtime's ([`Op`]), ending its block. `scope s { body }` is
//! `rt.scope_enter`, the body, `rt.scope_end` (waiting for its tasks), the
//! body's defers, then `rt.scope_exit`, giving the scope's `Result`. A
//! panic in the body unwinds through its defers to the scope's `catch`,
//! which stops it there; that path waits for the tasks too, then exits.
//! Leaving the body early (`return`, `break`, `continue`, `?`) is
//! `rt.scope_leave` before the body's defers. `s.spawn(f(a, b))` evaluates
//! what the call computes here, then hands the runtime a closure running
//! the call with those values captured. In a program that spawns, every
//! body starts, and every loop's head is, with a `tick`: a preemption point.

use super::lower::{Lowerer, unit, unsupported};
use super::lower_expr::Value;
use super::{BlockId, Callee, Deadline, Local, Op, Operand, Rvalue, Terminator, Ty};
use crate::ast::{Expr, ExprKind, Ident, ScopeExpr, evaluated_first, spawned_call, task_name};
use crate::check::Type;

/// `std.task`'s functions, which the runtime does.
const SLEEP: &str = "std.task.sleep";
const YIELD: &str = "std.task.yield_now";
/// The prelude's `Error`, which `Stopped.Failed` holds.
const ERROR: &str = "$prelude.Error";

impl Lowerer<'_> {
    /// `rt.op(args)`, written at source offset `at`, its value in `dest`;
    /// control goes on after it.
    pub(super) fn rt_into(&mut self, op: Op, args: Vec<Operand>, dest: Local, at: usize) {
        let next = self.block();
        self.terminate(Terminator::Call {
            callee: Callee::Runtime(op, at),
            args,
            dest,
            next,
            mutable: Vec::new(),
        });
        self.enter(next);
    }

    /// `rt.op(args)`, written at source offset `at`, its value in a new
    /// local of type `ty`.
    pub(super) fn rt(&mut self, op: Op, args: Vec<Operand>, ty: Ty, at: usize) -> Operand {
        let dest = self.local(ty, None);
        self.rt_into(op, args, dest, at);
        Operand::local(dest)
    }

    /// Reads every receiving end bound in the name scopes from `from` in,
    /// so that it lives to here: compiled code lets go of a local at its
    /// block's end, and a channel whose last receiving end is gone is
    /// unread, which a sender sees.
    pub(super) fn keep_receivers(&mut self, from: usize) {
        let mut held: Vec<Local> = (self.scopes[from..].iter().flatten())
            .map(|(_, local)| *local)
            .filter(|l| matches!(self.locals[l.0 as usize].ty, Ty::Receiver(_)))
            .collect();
        held.sort_by_key(|l| l.0);
        held.dedup();
        for local in held {
            if self.current.is_some() {
                let ty = self.locals[local.0 as usize].ty.clone();
                self.temp(ty, Rvalue::Use(Operand::local(local)));
            }
        }
    }

    /// A preemption point, in a program that spawns, may make a box the
    /// cycle collector looks at, or simulates call costs.
    pub(super) fn tick(&mut self) {
        // Compiled code counts down where tasks may run, and where the
        // cycle collector may have boxes to look at, as it runs there.
        let c = self.checked;
        let counts_down = *self.counts_down.get_or_insert_with(|| {
            c.uses_tasks || crate::check::makes_cells(&c.types, &c.structs, &c.enums)
        });
        if counts_down && self.current.is_some() {
            let next = self.block();
            self.terminate(Terminator::Tick { next });
            self.enter(next);
        }
    }

    /// `scope s word… { body }`.
    pub fn scope_expr(&mut self, expr: &Expr, scope: &ScopeExpr) -> Value {
        let (mut independent, mut limit, mut deadline) = (false, None, None);
        let mut pinned = false;
        let mut handler = None;
        // The values are evaluated in written order, as the scope starts.
        for word in &scope.words {
            let value = |this: &mut Self, arg: &Expr| -> Value {
                let value = this.expr(arg)?;
                Ok(value.map(|v| this.settle(v, &[], super::lower_operators::I64)))
            };
            match (word.name.name.as_str(), &word.arg) {
                ("independent", None) => independent = true,
                // `independent(f)`: each failure goes to `f`.
                ("independent", Some(f)) => {
                    let ty = self.value_ty(f)?;
                    let Some(value) = self.expr(f)? else {
                        return Ok(None);
                    };
                    independent = true;
                    handler = Some(self.settle(value, &[], ty));
                }
                // Kept for compiled code; the interpreter's one thread
                // runs everything anyway.
                ("pinned", None) => pinned = true,
                ("limit", Some(n)) => match value(self, n)? {
                    Some(n) => limit = Some(n),
                    None => return Ok(None),
                },
                (word @ ("within" | "until"), Some(ms)) => {
                    let kind = match word {
                        "within" => Deadline::Within,
                        _ => Deadline::Until,
                    };
                    match value(self, ms)? {
                        Some(ms) => deadline = Some((kind, ms)),
                        None => return Ok(None),
                    }
                }
                (other, _) => {
                    let what = match word.arg {
                        Some(_) => format!("a scope's `{other}(…)`"),
                        None => format!("a scope's `{other}`"),
                    };
                    return Err(unsupported(&what, word.name.span));
                }
            }
        }
        let result_ty = self.value_ty(expr)?;
        let name = scope.name.name.clone();
        let enter = Op::ScopeEnter {
            name: name.clone(),
            independent,
            typed: scope.error.is_some(),
            limit: limit.is_some(),
            deadline: deadline.as_ref().map(|(kind, _)| *kind),
            handler: handler.is_some(),
            pinned,
        };
        let args = limit
            .into_iter()
            .chain(deadline.map(|(_, ms)| ms))
            .chain(handler)
            .collect();
        let s = self.local(Ty::Scope, Some(name.clone()));
        self.rt_into(enter, args, s, expr.span.start);
        let outer = self.unwind;
        let catch = self.block();
        self.scopes.push(vec![(name, s)]);
        self.defers.push(Vec::new());
        self.task_scopes.push((s, self.defers.len() - 1, catch));
        self.set_unwind(Some(catch));
        // The body's closing `}`, where its end waits for the tasks.
        let close = scope.body.span.end.saturating_sub(1);
        let ended = match self.block_inner(&scope.body) {
            Ok(Some((value, tail))) if self.current.is_some() => {
                // The body's value, held apart from what its defers change.
                let value = match value {
                    Operand::Place(place) if !self.is_fixed(&place) => {
                        let ty = self.local_ty(&place, tail)?;
                        self.temp(ty, Rvalue::Use(Operand::Place(place)))
                    }
                    value => value,
                };
                self.rt(Op::ScopeEnd, vec![Operand::local(s)], Ty::Unit, close);
                // A channel received from in the body stays open while its
                // tasks finish, as a block's does to its end.
                self.keep_receivers(self.scopes.len() - 1);
                Ok(Some((value, tail)))
            }
            other => other,
        };
        self.task_scopes.pop();
        let value = self.close_defers(ended);
        self.scopes.pop();
        let value = value?;
        let result = self.local(result_ty, None);
        let join = self.block();
        if let Some(value) = value {
            self.rt_into(Op::ScopeExit, vec![Operand::local(s), value], result, close);
            self.goto(join);
        }
        // The catch: unwinding the body stops here.
        let saved = self.unwind;
        self.unwind = outer;
        self.enter(catch);
        let caught = self.block();
        self.terminate(Terminator::Catch {
            scope: s,
            next: caught,
        });
        self.enter(caught);
        self.rt(Op::ScopeEnd, vec![Operand::local(s)], Ty::Unit, close);
        self.rt_into(Op::ScopeExit, vec![Operand::local(s)], result, close);
        self.goto(join);
        self.unwind = saved;
        self.enter(join);
        Ok(Some(Operand::local(result)))
    }

    /// The type of a block's tail value at `place`.
    fn local_ty(
        &self,
        place: &super::Place,
        tail: Option<&Expr>,
    ) -> Result<Ty, super::Unsupported> {
        match tail {
            Some(tail) => self.value_ty(tail),
            None => Ok(self.locals[place.local.0 as usize].ty.clone()),
        }
    }

    /// Leaving the body of each scope opened at block depth `depth`, as an
    /// early exit crosses it: its tasks are cancelled and waited for.
    pub(super) fn leave_scopes_at(&mut self, depth: usize) {
        let leaving: Vec<Local> = (self.task_scopes.iter())
            .filter(|(_, at, _)| *at == depth)
            .map(|(s, _, _)| *s)
            .collect();
        for s in leaving {
            if self.current.is_some() {
                // Leaving cancels its tasks first, and reports no place.
                self.rt(Op::ScopeLeave, vec![Operand::local(s)], Ty::Unit, 0);
            }
        }
    }

    /// The catch of the innermost scope opened at block depth `depth`.
    pub(super) fn catch_at(&self, depth: usize) -> Option<BlockId> {
        (self.task_scopes.iter().rev())
            .find(|(_, at, _)| *at == depth)
            .map(|(_, _, catch)| *catch)
    }

    /// Compiled code reports an independent scope's failures through the
    /// prelude's `$report_failure`, so a program that spawns has its body.
    pub(super) fn report_failures(&mut self) {
        let report = format!("{}.$report_failure", crate::modules::PRELUDE_PATH);
        if self.funs.contains_key(&report) && !self.called.iter().any(|(k, _)| *k == report) {
            self.called.push((report, Vec::new()));
        }
    }

    /// `s.spawn(call)`: a task running the call, its arguments evaluated
    /// here first.
    pub fn spawn(&mut self, expr: &Expr, scope: Option<&Expr>, closure: &Expr) -> Value {
        let ty = self.checked_ty(expr);
        let Some(scope) = scope else {
            unreachable!("checked: `spawn` without a scope is E0474")
        };
        let result = match &ty {
            Type::Task(result) => result,
            Type::Actor(key, _) => return self.spawn_actor(expr, scope, closure, key),
            _ => unreachable!("checked: `spawn` gives a task or a handle"),
        };
        let Some(s) = self.expr(scope)? else {
            return Ok(None);
        };
        let Some(fun) = self.spawned_closure(closure)? else {
            return Ok(None);
        };
        let fails = matches!(&**result, Type::Enum(key, _) if key == crate::check::RESULT);
        // What `join` gives on failure holds the error as an `Error`.
        let error = match &**result {
            Type::Enum(_, args) if fails => match args.get(1) {
                Some(Type::Interface(..)) | None => None,
                Some(e) => {
                    let to = Type::Interface(ERROR.to_string(), Vec::new());
                    Some(self.table(&self.concrete(e), &to, expr.span)?)
                }
            },
            _ => None,
        };
        // `scope<E>`: a scope whose tasks fail with something else than an
        // `Error`.
        let typed = matches!(
            self.checked_ty(scope),
            Type::Struct(_, args) if args.first().is_some_and(|e| {
                !matches!(e, Type::Interface(key, _) if key == ERROR)
            })
        );
        self.report_failures();
        let op = Op::Spawn {
            name: task_name(spawned_call(closure)).to_string(),
            fails,
            error,
            typed,
        };
        let task = self.value_ty(expr)?;
        Ok(Some(self.rt(op, vec![s, fun], task, expr.span.start)))
    }

    /// The work `spawn` is given, `s.spawn(work(x))`, as a closure: the
    /// call's arguments evaluated here first, then a closure of the call.
    pub(super) fn spawned_closure(&mut self, closure: &Expr) -> Value {
        let ExprKind::Closure(c) = &closure.kind else {
            unreachable!("the parser wraps a spawned call in a closure")
        };
        let call = spawned_call(closure);
        self.scopes.push(Vec::new());
        let mut hidden = Vec::new();
        for early in evaluated_first(call) {
            if self.checked.conversions.contains_key(&early.id) {
                self.scopes.pop();
                return Err(unsupported(
                    "a spawned call's argument as an interface",
                    early.span,
                ));
            }
            let ty = self.value_ty(early)?;
            let Some(value) = self.expr(early)? else {
                self.scopes.pop();
                return Ok(None);
            };
            let name = format!("$spawn.{}", early.id.0);
            let local = self.local(ty, Some(name.clone()));
            self.assign_local(local, Rvalue::Use(value));
            self.bind(&name, local);
            hidden.push((early.id, name));
        }
        // Only now: while they were evaluated above, they were themselves.
        self.presets.extend(hidden.iter().cloned());
        let names: Vec<String> = hidden.iter().map(|(_, n)| n.clone()).collect();
        let made = self.closure_with(closure, c, &names);
        for (id, _) in &hidden {
            self.presets.remove(id);
        }
        self.scopes.pop();
        made
    }

    /// `t.join()`, `t.cancel(why)` and `t.name(text)`; a channel's
    /// methods; `task.sleep(ms)` and `task.yield_now()`. `None` for
    /// anything else.
    pub fn runtime_call(&mut self, call: &Expr, callee: &Expr, args: &[Expr]) -> Option<Value> {
        let key = self.checked.callees.get(&call.id);
        let op = match key.map(String::as_str) {
            Some(SLEEP) => Op::Sleep,
            Some(YIELD) => Op::Yield,
            Some(k) if k == crate::check::CHAN_NEW => Op::ChanNew,
            Some(k) if k == crate::check::CHAN_UNBOUNDED => Op::ChanUnbounded,
            Some(k) if k == crate::check::RING_NEW => Op::RingNew,
            _ => {
                let ExprKind::Field(base, name) = &callee.kind else {
                    return None;
                };
                // A handle's debug form is no message.
                if let Type::Actor(..) = self.checked_ty(base)
                    && name.name != "debug"
                {
                    return Some(self.actor_method(call, base, &name.name, args));
                }
                // A shield's calls, which the parser wrote, and the system's.
                if let ExprKind::Name(os) = &base.kind
                    && os == "$os"
                {
                    let op = match name.name.as_str() {
                        "shield_enter" => Op::ShieldEnter,
                        "shield_exit" => Op::ShieldExit,
                        "held_put" => Op::HeldPut,
                        "held_get" => Op::HeldGet,
                        // The real capabilities' calls, lowered but never
                        // run by the interpreter.
                        os if crate::check::os_signature(os).is_some() => Op::Os(os.to_string()),
                        _ => return None,
                    };
                    return Some(self.runtime_args(call, op, None, args));
                }
                let op = self.handle_method(base, name)?;
                return Some(self.runtime_args(call, op, Some(base), args));
            }
        };
        Some(self.runtime_args(call, op, None, args))
    }

    /// The runtime's operation `base.name(…)` is, on a task or a channel.
    fn handle_method(&self, base: &Expr, name: &Ident) -> Option<Op> {
        use crate::check::End;
        let op = match (self.checked_ty(base), name.name.as_str()) {
            (Type::Struct(key, _), "remaining") if key == super::lower_types::SCOPE => {
                Op::Remaining
            }
            (Type::Task(_), "join") => Op::Join,
            (Type::Task(_), "cancel") => Op::Cancel,
            (Type::Task(_), "name") => Op::Name,
            (Type::Chan(End::Send, _), "send") => Op::Send,
            (Type::Chan(End::Send, _), "try_send") => Op::TrySend { ring: false },
            (Type::Chan(End::Ring, _), "try_send") => Op::TrySend { ring: true },
            (Type::Chan(End::Send | End::Ring, _), "close") => Op::Close,
            (Type::Chan(End::Recv, _), "recv" | "next") => Op::Recv,
            (Type::Chan(End::Recv, _), "try_recv") => Op::TryRecv,
            _ => return None,
        };
        Some(op)
    }

    /// `op` called with `base` (if any), then `args`, evaluated in order.
    fn runtime_args(&mut self, call: &Expr, op: Op, base: Option<&Expr>, args: &[Expr]) -> Value {
        let all: Vec<&Expr> = base.into_iter().chain(args).collect();
        let mut operands = Vec::new();
        for (i, arg) in all.iter().enumerate() {
            let ty = self.value_ty(arg)?;
            let Some(value) = self.expr(arg)? else {
                return Ok(None);
            };
            operands.push(self.settle(value, &all[i + 1..], ty));
        }
        let ty = match self.ty_of(call)? {
            Some(ty) => ty,
            None => return Err(unsupported("a runtime call that never returns", call.span)),
        };
        if ty == Ty::Unit {
            let dest = self.local(Ty::Unit, None);
            self.rt_into(op, operands, dest, call.span.start);
            return Ok(Some(unit()));
        }
        Ok(Some(self.rt(op, operands, ty, call.span.start)))
    }
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
