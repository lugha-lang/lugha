//! Scopes and cancellation in the interpreter, as the runtime has them. A
//! scope's first failure (a task's panic or `Err`, or a panic of its body)
//! is kept and cancels its other tasks and its body with `.SiblingFailed`;
//! an `independent` scope lets its tasks fail alone. Cancelling marks a
//! task, which unwinds at its next pause or preemption point, silently: a
//! task waiting where a cancellation cuts the wait short wakes to do so.
//! A cancelled task's own scopes cancel their tasks with `.Parent`, up to
//! the scope that cancelled it. A scope's body unwinding stops at its
//! `catch`; one cancelled from outside goes on once the scope has ended.

use super::interp::{Flow, Run, Stop, Unwinding, Value};
use super::interp_tasks::{Resume, State};
use super::{BlockId, Local, Op};

/// `Reason`'s variants a cancellation gives.
const SIBLING: u32 = 0;
const PARENT: u32 = 1;
pub(super) const REQUESTED: u32 = 2;
pub(super) const DEADLINE: u32 = 3;

/// `FailureKind`'s variants.
pub(super) const ERROR: u32 = 0;
pub(super) const PANIC: u32 = 1;
pub(super) const PASSED: u32 = 2;

/// One scope, while its body runs.
pub(super) struct ScopeRec {
    /// The task running its body.
    pub owner: usize,
    pub name: String,
    pub independent: bool,
    /// `scope<E>`: its failure holds a task's error itself, not boxed.
    pub typed: bool,
    /// Every task it started, in order.
    pub tasks: Vec<usize>,
    /// How many of its running tasks are actors.
    pub actors: usize,
    pub running: usize,
    /// The owner's wait for its tasks, if it waits.
    waiting: Option<u32>,
    /// Its first failure: the failing task's name and a `FailureKind`.
    pub failed: Option<(String, Value)>,
    /// `limit n`: how many of its tasks may run at once.
    pub limit: Option<i128>,
    /// The tasks waiting in `spawn` for room under the limit, with their
    /// waits.
    pub room: Vec<(usize, u32)>,
    /// When its deadline passes, on the interpreter's clock: its own or
    /// its enclosing scope's, whichever is earlier.
    pub deadline: Option<u64>,
    /// Whether the deadline is still to fire: its body runs, and it hasn't
    /// passed.
    pub timed: bool,
    /// `independent(f)`'s `f`, which each failing task runs.
    pub handler: Option<Value>,
}

/// The root scope, which `main` may take.
const ROOT: usize = 0;

impl ScopeRec {
    /// The root scope: `main`'s, whose tasks finish before the program.
    pub(super) fn root() -> Self {
        ScopeRec {
            owner: 0,
            name: "main".into(),
            independent: false,
            typed: false,
            tasks: Vec::new(),
            actors: 0,
            running: 0,
            waiting: None,
            failed: None,
            limit: None,
            room: Vec::new(),
            deadline: None,
            timed: false,
            handler: None,
        }
    }
}

impl Run<'_, '_> {
    /// `main` has returned `end`'s exit code, or stopped: the root scope's
    /// tasks finish first.
    pub(super) fn main_done(&mut self, end: Result<i32, Stop>) -> Result<Flow, Stop> {
        self.sched.main_end = Some(end);
        self.stop_idle_scope(ROOT)?;
        if self.sched.scopes[ROOT].running > 0 {
            let wait = self.park(false);
            self.sched.scopes[ROOT].waiting = Some(wait);
            return Ok(Flow::Pause);
        }
        self.main_end()
    }

    /// The program ends as `main` did, or with 101 when a root task failed.
    pub(super) fn main_end(&mut self) -> Result<Flow, Stop> {
        let mut end = self.sched.main_end.take().expect("`main` has ended");
        if let Some((task, kind)) = self.sched.scopes[ROOT].failed.take() {
            self.heap.release(kind)?;
            if end.is_ok() {
                end = Err(Stop::Panic(format!("task `{task}` failed")));
            }
        }
        Ok(Flow::End(self.finish().and(end)))
    }

    /// Cancels `task` with `reason` (a `Reason`), made by scope `by`, or
    /// by nothing (the whole task) when `None`; its first cancellation
    /// counts.
    pub(super) fn cancel(
        &mut self,
        task: usize,
        reason: Value,
        by: Option<usize>,
    ) -> Result<(), Stop> {
        let t = &mut self.sched.tasks[task];
        if t.state == State::Done || t.cancelled.is_some() {
            return Ok(());
        }
        t.cancelled = Some((reason, by));
        let scopes: Vec<usize> = t.scopes.iter().rev().copied().collect();
        for s in scopes {
            if !self.reaches(task, s) {
                break;
            }
            self.cancel_tasks(s, PARENT)?;
        }
        // A shield holds the cancellation off until its deadline.
        if self.sched.tasks[task].state == State::Waiting(true) && !self.shielded(task) {
            self.make_ready(task, Resume::Cancel)?;
        }
        Ok(())
    }

    /// Whether `task`'s cancellation reaches its scope `s`: made by `s` or
    /// a scope outside it, or by no scope of the task's at all.
    fn reaches(&self, task: usize, s: usize) -> bool {
        let t = &self.sched.tasks[task];
        let by = t.cancelled.as_ref().and_then(|(_, by)| *by);
        let mut inside = false;
        for &at in t.scopes.iter().rev() {
            if at == s {
                inside = true;
            }
            if Some(at) == by {
                return inside;
            }
        }
        true
    }

    /// Cancels every unfinished task `s` started, the latest first.
    pub(super) fn cancel_tasks(&mut self, s: usize, reason: u32) -> Result<(), Stop> {
        let tasks: Vec<usize> = self.sched.scopes[s].tasks.iter().rev().copied().collect();
        for task in tasks {
            self.cancel(task, Value::Variant(reason, Vec::new()), Some(s))?;
        }
        Ok(())
    }

    /// `s` failed with `kind`, in the task `task`: the first failure is
    /// kept and cancels the rest; a later one is let go of.
    pub(super) fn scope_fail(&mut self, s: usize, kind: Value, task: String) -> Result<(), Stop> {
        if self.sched.scopes[s].failed.is_some() {
            return self.heap.release(kind);
        }
        self.sched.scopes[s].failed = Some((task, kind));
        self.cancel_tasks(s, SIBLING)?;
        let owner = self.sched.scopes[s].owner;
        if owner != self.sched.current {
            self.cancel(owner, Value::Variant(SIBLING, Vec::new()), Some(s))?;
        }
        Ok(())
    }

    /// A task `s` just started: one failed already, or being left, stops
    /// it at once.
    pub(super) fn task_started(&mut self, s: usize, task: usize) -> Result<(), Stop> {
        let scope = &mut self.sched.scopes[s];
        scope.tasks.push(task);
        scope.running += 1;
        let owner = scope.owner;
        if scope.failed.is_some() {
            self.cancel(task, Value::Variant(SIBLING, Vec::new()), Some(s))?;
        } else if self.sched.tasks[owner].cancelled.is_some() && self.reaches(owner, s) {
            self.cancel(task, Value::Variant(PARENT, Vec::new()), Some(s))?;
        }
        Ok(())
    }

    /// One of `s`'s tasks has ended: its owner, waiting for the last,
    /// wakes, as does a task waiting for room under its limit.
    pub(super) fn task_left(&mut self, s: usize) -> Result<(), Stop> {
        let scope = &mut self.sched.scopes[s];
        scope.running -= 1;
        // Each looks for room again, in the order they came.
        for (task, wait) in std::mem::take(&mut scope.room) {
            self.wake(task, Some(wait), Resume::Redo)?;
        }
        if self.sched.scopes[s].waiting.is_some() {
            self.stop_idle_scope(s)?;
        }
        let scope = &mut self.sched.scopes[s];
        if scope.running == 0
            && let Some(wait) = scope.waiting.take()
        {
            let owner = scope.owner;
            self.wake(owner, Some(wait), Resume::Redo)?;
        }
        Ok(())
    }

    /// Once only actors run in `s`, while its body waits: they stop.
    fn stop_idle_scope(&mut self, s: usize) -> Result<(), Stop> {
        let scope = &self.sched.scopes[s];
        if scope.running > 0 && scope.running == scope.actors {
            self.stop_actors(s)?;
        }
        Ok(())
    }

    /// Waits for `s`'s tasks: `None` once none runs.
    fn scope_wait(&mut self, s: usize) -> Result<Option<Flow>, Stop> {
        self.stop_idle_scope(s)?;
        if self.sched.scopes[s].running == 0 {
            return Ok(None);
        }
        // Its owner waits even if cancelled: nothing outlives its scope.
        let wait = self.park(false);
        self.sched.scopes[s].waiting = Some(wait);
        Ok(Some(Flow::Pause))
    }

    /// A scope's start, end, early leaving or exit.
    pub(super) fn scope_op(
        &mut self,
        op: &Op,
        args: &[Value],
        dest: Local,
        next: BlockId,
    ) -> Result<Flow, Stop> {
        if let Op::ScopeEnter {
            name,
            independent,
            typed,
            limit,
            deadline,
            handler,
            ..
        } = op
        {
            let mut args = args.iter();
            let mut int = || match args.next() {
                Some(Value::Int(n)) => Ok(*n),
                other => Err(Stop::Bug(format!("a scope setting of {other:?}"))),
            };
            let limit = if *limit { Some(int()?) } else { None };
            if limit.is_some_and(|n| n < 1) {
                return Err(Stop::Panic("a scope's limit must be at least 1".into()));
            }
            let own = match deadline {
                Some(kind) => Some((*kind, int()?)),
                None => None,
            };
            let deadline = self.deadline(own);
            let handler = match handler {
                true => {
                    let f = (args.next().cloned())
                        .ok_or_else(|| Stop::Bug("a scope without its handler".into()))?;
                    self.heap.retain(&f)?;
                    Some(f)
                }
                false => None,
            };
            let s = self.sched.scopes.len();
            self.sched.scopes.push(ScopeRec {
                owner: self.sched.current,
                name: name.clone(),
                independent: *independent,
                typed: *typed,
                tasks: Vec::new(),
                actors: 0,
                running: 0,
                waiting: None,
                failed: None,
                limit,
                room: Vec::new(),
                deadline,
                timed: deadline.is_some(),
                handler,
            });
            self.cur().scopes.push(s);
            return self.complete(dest, next, Value::Int(s as i128));
        }
        let Value::Int(s) = args[0] else {
            return Err(Stop::Bug(format!("a scope that is {:?}", args[0])));
        };
        let s = s as usize;
        match op {
            Op::Remaining => {
                let left = self.remaining(s);
                self.complete(dest, next, left)
            }
            Op::ScopeEnd => match self.scope_wait(s)? {
                Some(flow) => Ok(flow),
                None => self.complete(dest, next, Value::Unit),
            },
            Op::ScopeLeave => {
                self.cancel_tasks(s, PARENT)?;
                if let Some(flow) = self.scope_wait(s)? {
                    return Ok(flow);
                }
                // A failure meanwhile is dropped, as the exit goes on.
                if let Some((_, kind)) = self.sched.scopes[s].failed.take() {
                    self.heap.release(kind)?;
                }
                self.scope_pop(s)?;
                self.complete(dest, next, Value::Unit)
            }
            _ => self.scope_exit(s, args.get(1), dest, next),
        }
    }

    /// Ends `s` as the running task's scope; a cancellation it made is over.
    fn scope_pop(&mut self, s: usize) -> Result<(), Stop> {
        self.sched.scopes[s].timed = false;
        if let Some(f) = self.sched.scopes[s].handler.take() {
            self.heap.release(f)?;
        }
        let task = self.cur();
        task.scopes.retain(|&at| at != s);
        if task
            .cancelled
            .as_ref()
            .is_some_and(|(_, by)| *by == Some(s))
        {
            task.cancelled = None;
        }
        Ok(())
    }

    /// The scope ends: `Err` with its failure, else `Ok` with `value`. A
    /// cancellation from outside goes on unwinding from here.
    fn scope_exit(
        &mut self,
        s: usize,
        value: Option<&Value>,
        dest: Local,
        next: BlockId,
    ) -> Result<Flow, Stop> {
        let failed = self.sched.scopes[s].failed.take();
        self.scope_pop(s)?;
        if self.cur().cancelled.is_some() {
            if let Some((_, kind)) = failed {
                self.heap.release(kind)?;
            }
            return Ok(Flow::Cancel);
        }
        let result = match (failed, value) {
            (Some((task, kind)), _) => {
                let failure = Value::Parts(vec![Value::Str(task.into()), kind]);
                Value::Variant(1, vec![failure])
            }
            (None, Some(value)) => {
                self.heap.retain(value)?;
                Value::Variant(0, vec![value.clone()])
            }
            (None, None) => return Err(Stop::Bug("a scope caught nothing".into())),
        };
        self.complete(dest, next, result)
    }

    /// A scope's body stopped unwinding at its edge: a panic fails the
    /// scope; then its tasks are cancelled.
    pub(super) fn catch(&mut self, scope: Local, next: BlockId) -> Result<Flow, Stop> {
        let top = self.stack.last_mut().expect("a catch runs in a live frame");
        let Value::Int(s) = top.locals[scope.0 as usize] else {
            return Err(Stop::Bug("a catch without its scope".into()));
        };
        top.block = next.0 as usize;
        let s = s as usize;
        if let Some(Unwinding::Panic(message)) = self.unwinding.take() {
            let kind = Value::Variant(PANIC, vec![Value::Str(message.into())]);
            let name = self.sched.scopes[s].name.clone();
            self.scope_fail(s, kind, name)?;
        }
        let reason = if self.sched.scopes[s].failed.is_some() {
            SIBLING
        } else {
            PARENT
        };
        self.cancel_tasks(s, reason)?;
        Ok(Flow::Next)
    }
}
