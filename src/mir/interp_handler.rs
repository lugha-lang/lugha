//! `independent(f)`: a task of such a scope that fails runs `f` with its
//! `Failure` first, in its own task, and ends once `f` returns. Its
//! outcome waits meanwhile, and is how the task ended whatever `f` does;
//! a panic in `f` fails the scope, independent as it is.

use super::interp::{Flow, Run, Stop, Value, find, frame};
use super::interp_scopes::{ERROR, PANIC};
use super::interp_tasks::Outcome;

/// `Result`'s `Err`.
const ERR: u32 = 1;

impl Run<'_, '_> {
    /// The running task ended with `outcome`. If its scope has a handler
    /// and this is a failure, the handler's frame is pushed, the outcome
    /// set aside, and the task goes on (`Ok(Flow::Next)`); else the
    /// outcome comes back.
    pub(super) fn run_handler(&mut self, outcome: Outcome) -> Result<Result<Flow, Outcome>, Stop> {
        let task = &self.sched.tasks[self.sched.current];
        let Some(scope) = task.started_in else {
            return Ok(Err(outcome));
        };
        let Some(handler) = self.sched.scopes[scope].handler.clone() else {
            return Ok(Err(outcome));
        };
        let typed = self.sched.scopes[scope].typed;
        let kind = match (&outcome, &task.fails) {
            (Outcome::Returned(Value::Variant(ERR, payload)), Some(table)) => {
                let error = payload[0].clone();
                self.heap.retain(&error)?;
                let held = match table {
                    Some(table) if !typed => {
                        super::interp_interfaces::boxed(&mut self.heap, table, error)?
                    }
                    _ => error,
                };
                Value::Variant(ERROR, vec![held])
            }
            (Outcome::Panicked(message), _) => {
                Value::Variant(PANIC, vec![Value::Str(message.as_str().into())])
            }
            _ => return Ok(Err(outcome)),
        };
        let failure = Value::Parts(vec![Value::Str(task.name.as_str().into()), kind]);
        let Value::Fun(code, env) = &handler else {
            return Err(Stop::Bug(format!("a scope's handler that is {handler:?}")));
        };
        if let Some(env) = env {
            self.heap.retain(&Value::Obj(*env))?;
        }
        let env = env.map_or(Value::Unit, Value::Obj);
        let body = find(self.bodies, code);
        self.stack_bytes += body.frame_bytes;
        // Arguments are lent: what the frame was given is let go of once
        // it ends, as a caller lets go of its operands.
        self.stack
            .push(frame(body, vec![env.clone(), failure.clone()]));
        self.sched.tasks[self.sched.current].handled = Some((outcome, vec![env, failure]));
        Ok(Ok(Flow::Next))
    }

    /// The handler's frame has ended with `how`: the task's own outcome,
    /// set aside while it ran, if it ran.
    pub(super) fn handled(&mut self, how: Outcome) -> Result<Outcome, Stop> {
        let Some((saved, lent)) = self.sched.tasks[self.sched.current].handled.take() else {
            return Ok(how);
        };
        for value in lent {
            self.heap.release(value)?;
        }
        match how {
            Outcome::Returned(value) => self.heap.release(value)?,
            Outcome::Panicked(message) => {
                let task = &self.sched.tasks[self.sched.current];
                let scope = task.started_in.expect("a handler runs in a spawned task");
                let kind = Value::Variant(PANIC, vec![Value::Str(message.into())]);
                self.scope_fail(scope, kind, task.name.clone())?;
            }
            Outcome::Cancelled => {}
        }
        Ok(saved)
    }
}

#[cfg(test)]
#[path = "handler_tests.rs"]
mod tests;
