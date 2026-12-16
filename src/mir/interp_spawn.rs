//! Starting, joining and ending tasks in the interpreter. A spawned task
//! holds its closure and its handle until it ends; its handle keeps what
//! `join` gives, `Ok` with the call's value or `Err` with how it stopped,
//! once it has. A task's panic, or the `Err` its call returns, fails its
//! scope unless the scope is `independent`.

use super::interp::{Flow, Run, Stop, Value, find, frame};
use super::interp_heap::Contents;
use super::interp_tasks::{Outcome, Resume, State, Task};
use super::{BlockId, Local};

/// The `Stopped` variants `join` gives, and `Result`'s.
const CANCELLED: u32 = 0;
const FAILED: u32 = 1;
const PANICKED: u32 = 2;
const OK: u32 = 0;
const ERR: u32 = 1;

impl Run<'_, '_> {
    /// The task a handle names.
    pub(super) fn task_of(&self, handle: &Value) -> Result<usize, Stop> {
        match handle {
            Value::Obj(r) => match self.heap.get(*r)? {
                Contents::Task(id, _) => Ok(*id),
                other => Err(Stop::Bug(format!("a task handle that is {other:?}"))),
            },
            other => Err(Stop::Bug(format!("a task handle that is {other:?}"))),
        }
    }

    /// `s.spawn(call)`: a new task running `closure`, queued behind the
    /// ready ones; its handle.
    pub(super) fn spawn(
        &mut self,
        args: &[Value],
        name: &str,
        fails: Option<Option<String>>,
    ) -> Result<Value, Stop> {
        let (Value::Int(scope), closure) = (&args[0], &args[1]) else {
            return Err(Stop::Bug(format!("a spawn in {:?}", args[0])));
        };
        let scope = *scope as usize;
        let Value::Fun(code, env) = closure else {
            return Err(Stop::Bug(format!("a task running {closure:?}")));
        };
        self.heap.retain(closure)?;
        let body = find(self.bodies, code);
        let id = self.sched.tasks.len();
        let handle = self.heap.alloc(Contents::Task(id, None));
        self.heap.retain(&handle)?;
        let first = frame(body, vec![env.map_or(Value::Unit, Value::Obj)]);
        let mut task = Task::new(name, vec![first], body.frame_bytes);
        task.started_in = Some(scope);
        task.handle = match handle {
            Value::Obj(r) => Some(r),
            _ => unreachable!("`alloc` gives an object"),
        };
        task.closure = closure.clone();
        task.fails = fails;
        self.sched.tasks.push(task);
        self.sched.ready.push_back(id);
        self.task_started(scope, id)?;
        Ok(handle)
    }

    /// `t.join()`: the task's value or how it stopped, once it has ended.
    pub(super) fn join(
        &mut self,
        handle: &Value,
        dest: Local,
        next: BlockId,
    ) -> Result<Flow, Stop> {
        let Value::Obj(r) = handle else {
            return Err(Stop::Bug(format!("a join of {handle:?}")));
        };
        let (id, done) = match self.heap.get(*r)? {
            Contents::Task(id, done) => (*id, done.clone()),
            other => return Err(Stop::Bug(format!("a join of {other:?}"))),
        };
        if let Some(value) = done {
            self.heap.retain(&value)?;
            return self.complete(dest, next, value);
        }
        let wait = self.park(true);
        let current = self.sched.current;
        self.sched.tasks[id].joiners.push((current, wait));
        Ok(Flow::Pause)
    }

    /// The running task, a spawned one, has ended: its joiners and scope
    /// see how.
    pub(super) fn task_done(&mut self, outcome: Outcome) -> Result<Flow, Stop> {
        // A handler's frame ended: the task's own outcome stands. Else a
        // failure in an `independent(f)` scope runs the handler first.
        let outcome = if self.cur().handled.is_some() {
            self.handled(outcome)?
        } else {
            match self.run_handler(outcome)? {
                Ok(flow) => return Ok(flow),
                Err(outcome) => outcome,
            }
        };
        self.actor_ended(matches!(outcome, Outcome::Panicked(_)))?;
        let current = self.sched.current;
        let task = &mut self.sched.tasks[current];
        let closure = std::mem::replace(&mut task.closure, Value::Unit);
        let (name, fails) = (task.name.clone(), task.fails.clone());
        let scope = task.started_in.expect("a spawned task has its scope");
        let cancelled = task.cancelled.take();
        self.heap.release(closure)?;
        let independent = self.sched.scopes[scope].independent;
        let typed = self.sched.scopes[scope].typed;
        let stopped = |how: u32, payload: Value| {
            Value::Variant(ERR, vec![Value::Variant(how, vec![payload])])
        };
        let joined = match outcome {
            Outcome::Returned(Value::Variant(ERR, mut payload)) if let Some(table) = fails => {
                let error = payload.pop().expect("`Err` has its error");
                // `Stopped.Failed` holds an `Error`: the error, boxed. So
                // does the scope's failure, but under `scope<E>`.
                let (boxed, extra) = match table {
                    Some(table) => {
                        self.heap.retain(&error)?;
                        let boxed =
                            super::interp_interfaces::boxed(&mut self.heap, &table, error.clone())?;
                        (boxed, Some(error.clone()))
                    }
                    None => (error.clone(), None),
                };
                if !independent {
                    let held = if typed { error } else { boxed.clone() };
                    self.heap.retain(&held)?;
                    let kind = Value::Variant(super::interp_scopes::ERROR, vec![held]);
                    self.scope_fail(scope, kind, name)?;
                }
                // The reference taken for the box, which holds its own.
                if let Some(extra) = extra {
                    self.heap.release(extra)?;
                }
                stopped(FAILED, boxed)
            }
            // A call returning a `Result` gives its own `Ok`, not one
            // wrapped in another.
            Outcome::Returned(value @ Value::Variant(OK, _)) if fails.is_some() => value,
            Outcome::Returned(value) => Value::Variant(OK, vec![value]),
            Outcome::Panicked(message) => {
                let message = Value::Str(message.into());
                if !independent {
                    let kind = Value::Variant(super::interp_scopes::PANIC, vec![message.clone()]);
                    self.scope_fail(scope, kind, name)?;
                }
                stopped(PANICKED, message)
            }
            Outcome::Cancelled => {
                let reason = cancelled.map(|(r, _)| r);
                stopped(
                    CANCELLED,
                    reason.ok_or_else(|| Stop::Bug("an uncancelled task cancelled".into()))?,
                )
            }
        };
        let task = &mut self.sched.tasks[current];
        task.state = State::Done;
        let handle = task.handle.expect("a spawned task has its handle");
        let joiners = std::mem::take(&mut task.joiners);
        match self.heap.get_mut(handle)? {
            Contents::Task(_, done) => *done = Some(joined),
            other => return Err(Stop::Bug(format!("a task handle that is {other:?}"))),
        }
        // The runtime wakes the latest joiner first.
        for (joiner, wait) in joiners.into_iter().rev() {
            self.wake(joiner, Some(wait), Resume::Redo)?;
        }
        self.task_left(scope)?;
        self.heap.release(Value::Obj(handle))?;
        Ok(Flow::Pause)
    }
}
