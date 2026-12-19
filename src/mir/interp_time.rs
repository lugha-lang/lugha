//! Time in the interpreter, as the runtime has it run deterministic: a
//! scope's deadline, a shield, and `spawn` waiting for room under a
//! scope's `limit`. The clock is virtual: it moves only when every task
//! waits, jumping to the earliest of a sleeper's wake, a scope's deadline
//! and the end of a shield holding a cancellation off, so a task busy
//! past its deadline is never stopped here.
//!
//! - A scope's deadline is its own (`within ms` on, or `until t`) or its
//!   enclosing scope's, whichever is earlier. When it passes, the scope
//!   fails with `.Deadline` (unless something failed first), and its
//!   tasks and body are cancelled with `.Deadline`.
//! - `shield within ms { … }` holds cancellation off for its task until
//!   its block ends or `ms` pass: a wait in it isn't cut short until then.
//!   One entered while its task already unwinds (in a `defer`) is cut off
//!   by a second unwind, which the shield's edge stops, giving the first
//!   one back.

use super::interp::{Flow, Run, Stop, Unwinding, Value};
use super::interp_scopes::{DEADLINE, PASSED};
use super::interp_tasks::{Resume, State};
use super::{BlockId, Deadline, Local, Op};

/// A task's shield, while it is in one.
#[derive(Default)]
pub(super) struct Shield {
    /// How many shields it is in: the innermost's end lifts the hold.
    pub depth: u32,
    /// When the hold ends, the earliest of nested shields' deadlines.
    pub until: u64,
    /// Whether the outermost was entered while its task unwound.
    pub in_unwind: bool,
    /// The unwind a cut-off interrupted, given back at the shield's edge.
    pub outer: Option<Unwinding>,
}

impl Run<'_, '_> {
    /// The deadline of a scope starting now, given its own, if any.
    pub(super) fn deadline(&mut self, own: Option<(Deadline, i128)>) -> Option<u64> {
        let now = self.sched.now;
        let ms = |n: i128| u64::try_from(n).ok();
        // As the runtime does, a negative value means no deadline.
        let own = match own {
            Some((Deadline::Within, n)) => ms(n).map(|n| now.saturating_add(n)),
            Some((Deadline::Until, n)) => ms(n),
            None => None,
        };
        let task = &self.sched.tasks[self.sched.current];
        let outer = task.scopes.last().copied().or(task.started_in);
        let inherited = outer.and_then(|s| self.sched.scopes[s].deadline);
        match (own, inherited) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// `s.remaining()`: the milliseconds left, at least 0, or `None`.
    pub(super) fn remaining(&self, s: usize) -> Value {
        match self.sched.scopes[s].deadline {
            Some(at) => {
                let left = at.saturating_sub(self.sched.now);
                Value::Variant(1, vec![Value::Int(i128::from(left))])
            }
            None => Value::Variant(0, Vec::new()),
        }
    }

    /// Before `s.spawn(…)`: while the scope's limit is reached, the
    /// spawning task waits, and tries again once one of its tasks ends.
    pub(super) fn wait_for_room(&mut self, scope: &Value) -> Result<Option<Flow>, Stop> {
        let Value::Int(s) = *scope else {
            return Err(Stop::Bug(format!("a scope that is {scope:?}")));
        };
        let s = s as usize;
        let rec = &self.sched.scopes[s];
        if rec.limit.is_none_or(|n| (rec.running as i128) < n) {
            return Ok(None);
        }
        let wait = self.park(true);
        let current = self.sched.current;
        self.sched.scopes[s].room.push((current, wait));
        Ok(Some(Flow::Pause))
    }

    /// Whether `task`'s cancellation is held off by a shield.
    pub(super) fn shielded(&self, task: usize) -> bool {
        let shield = &self.sched.tasks[task].shield;
        shield.depth > 0 && self.sched.now < shield.until
    }

    /// Whether `task`, unwinding already, unwinds again: a shield entered
    /// as it unwound is past its deadline, with a cancellation held.
    pub(super) fn cut_off(&self, task: usize) -> bool {
        let t = &self.sched.tasks[task];
        t.shield.depth > 0
            && t.shield.in_unwind
            && t.shield.outer.is_none()
            && t.cancelled.is_some()
            && !self.shielded(task)
    }

    /// A cancellation unwinding a task already unwinding, in a shield
    /// past its deadline, is the shield's cut-off: the first unwind waits
    /// at the shield's edge.
    pub(super) fn set_aside_for_cut_off(&mut self, why: &Unwinding) {
        let current = self.sched.current;
        if self.unwinding.is_some() && *why == Unwinding::Cancel && self.cut_off(current) {
            self.sched.tasks[current].shield.outer = self.unwinding.take();
        }
    }

    /// When the clock next has something to do: a sleeper's wake, a
    /// scope's deadline, or the end of a shield holding a waiting task's
    /// cancellation; `None` if nothing will ever happen.
    pub(super) fn next_time(&self) -> Option<u64> {
        let sleeper = self
            .sched
            .sleepers
            .first_key_value()
            .map(|(&(at, _), _)| at);
        let deadlines = (self.sched.scopes.iter())
            .filter(|s| s.timed)
            .filter_map(|s| s.deadline);
        let shields = (self.sched.tasks.iter())
            .filter(|t| t.shield.depth > 0 && t.cancelled.is_some())
            .filter(|t| t.state == State::Waiting(true))
            .map(|t| t.shield.until);
        sleeper.into_iter().chain(deadlines).chain(shields).min()
    }

    /// Fires what is due now: scopes past their deadline, the latest
    /// started first, as the runtime keeps them (a body in two scopes
    /// whose deadlines pass together is cancelled by the inner one), and
    /// shields past theirs, whose waiting tasks wake to unwind.
    pub(super) fn fire_times(&mut self) -> Result<(), Stop> {
        let now = self.sched.now;
        for s in (0..self.sched.scopes.len()).rev() {
            let scope = &mut self.sched.scopes[s];
            if !scope.timed || scope.deadline.is_none_or(|at| at > now) {
                continue;
            }
            scope.timed = false;
            if scope.failed.is_none() {
                scope.failed = Some((scope.name.clone(), Value::Variant(PASSED, Vec::new())));
            }
            let owner = scope.owner;
            self.cancel_tasks(s, DEADLINE)?;
            self.cancel(owner, Value::Variant(DEADLINE, Vec::new()), Some(s))?;
        }
        for task in 0..self.sched.tasks.len() {
            let t = &self.sched.tasks[task];
            if t.shield.depth > 0
                && t.shield.until <= now
                && t.cancelled.is_some()
                && t.state == State::Waiting(true)
            {
                self.make_ready(task, Resume::Cancel)?;
            }
        }
        Ok(())
    }

    /// A shield's start, end, edge and the code past it.
    pub(super) fn shield_op(
        &mut self,
        op: &Op,
        args: &[Value],
        dest: Local,
        next: BlockId,
    ) -> Result<Flow, Stop> {
        let now = self.sched.now;
        let unwinding = self.unwinding.is_some();
        let current = self.sched.current;
        let shield = &mut self.sched.tasks[current].shield;
        let value = match op {
            Op::ShieldEnter => {
                let ms = match args.first() {
                    Some(Value::Int(ms)) => u64::try_from(*ms).unwrap_or(0),
                    other => return Err(Stop::Bug(format!("a shield of {other:?}"))),
                };
                let until = now.saturating_add(ms);
                if shield.depth == 0 {
                    shield.until = until;
                    shield.in_unwind = unwinding;
                } else {
                    shield.until = shield.until.min(until);
                }
                shield.depth += 1;
                Value::Unit
            }
            Op::ShieldExit => {
                if shield.depth > 0 {
                    shield.depth -= 1;
                    if shield.depth == 0 {
                        shield.until = 0;
                        shield.in_unwind = false;
                    }
                }
                Value::Unit
            }
            // A cut-off gives back the unwind it interrupted; any other
            // unwind goes on past the shield.
            Op::ShieldCaught => match shield.outer.take() {
                Some(first) => {
                    self.unwinding = Some(first);
                    Value::Bool(true)
                }
                None => Value::Bool(false),
            },
            // Reached only past a cut-off: there is no value to go on with.
            Op::ShieldLost => return Ok(Flow::End(Err(Stop::Panic(LOST.to_string())))),
            // A cancellation held meanwhile applies now.
            _ if self.cancel_due() => return Ok(Flow::Cancel),
            _ => Value::Unit,
        };
        self.complete(dest, next, value)
    }
}

/// What a cut-off shield with a value ends the run with, as the runtime
/// reports it.
const LOST: &str = "a shield with a value was cut off at its deadline while its task unwound";

#[cfg(test)]
#[path = "time_tests.rs"]
mod tests;
