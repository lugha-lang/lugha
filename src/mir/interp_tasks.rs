//! Green threads in the interpreter, run as the runtime runs them on one
//! worker: one queue of ready tasks, first in, first out. A spawned task
//! joins the back and its spawner goes on; a task a send, a close or a
//! finished task wakes joins the back and its waker goes on; a yield, and
//! a preemption once a task's turn of [`BUDGET`] ticks is spent, lets every
//! ready task run first. Sleepers wake on the interpreter's own clock,
//! which jumps to the earliest when nothing is ready; with nothing ready
//! and nobody asleep, the program is deadlocked.
//!
//! The running task's frames are the run's own; a switch puts them back
//! in its record and takes out the next one's. A waiting task stays at the
//! call it waits in: whoever wakes it says what that call does when it
//! runs again ([`Resume`]).

use std::collections::{BTreeMap, VecDeque};

use super::interp::{Flow, Frame, Run, Stop, Unwinding, Value};
use super::interp_heap::ObjRef;
use super::interp_place::read;
use super::{BlockId, Callee, Local, Op, Terminator};

/// A task's ticks between preemptions, as the runtime counts them.
pub(super) const BUDGET: i64 = 4096;

/// What a task does first when it runs again.
#[derive(Debug, Clone)]
pub(super) enum Resume {
    /// Nothing: it starts, or goes on where it was.
    Go,
    /// The call it waited in gives this value.
    Value(Value),
    /// Its turn after a yield: cancelled, it unwinds; else it steps past.
    Turn,
    /// The call it waited in runs again, what it waited for done.
    Redo,
    /// It was cancelled while waiting: it unwinds from there.
    Cancel,
    /// Its wait ended in a panic: a send on a channel closed meanwhile.
    Panic(String),
}

/// Where a task is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    Ready,
    Running,
    /// Waiting, and whether a cancellation cuts the wait short.
    Waiting(bool),
    Done,
}

/// How a spawned task ended.
pub(super) enum Outcome {
    Returned(Value),
    Panicked(String),
    Cancelled,
}

/// One green thread.
pub(super) struct Task<'a> {
    /// Its frames, while another task runs.
    pub stack: Vec<Frame<'a>>,
    pub stack_bytes: u64,
    pub unwinding: Option<Unwinding>,
    pub state: State,
    pub resume: Resume,
    pub budget: i64,
    /// Its current wait's number: a waker from an older one is stale.
    pub wait: u32,
    /// Its cancellation: a `Reason`, and the scope that made it (`None`:
    /// the whole task, by `cancel`).
    pub cancelled: Option<(Value, Option<usize>)>,
    /// The scopes whose bodies it runs, innermost last.
    pub scopes: Vec<usize>,
    /// The scope that started it; `None` for `main`.
    pub started_in: Option<usize>,
    pub handle: Option<ObjRef>,
    /// The closure it runs, held until it ends.
    pub closure: Value,
    pub name: String,
    /// Whether its call returns a `Result`, whose `Err` fails it, and the
    /// table making that error an `Error`, unless it is one.
    pub fails: Option<Option<String>>,
    /// The tasks waiting to join it, with their waits.
    pub joiners: Vec<(usize, u32)>,
    /// The channels whose queues it waits in.
    pub waits: Vec<Value>,
    /// What a `select`'s receiving arm took.
    pub selected: Option<Value>,
    /// The shield it is in, if any.
    pub shield: super::interp_time::Shield,
    /// Its actor, when it is one's task.
    pub actor: Option<Box<super::interp_actors::Actor>>,
    /// How it ended, while its scope's `independent(f)` handler runs,
    /// and what the handler's frame was lent.
    pub handled: Option<(Outcome, Vec<Value>)>,
    /// The boxes whose debug form it is writing in Lugha, outermost
    /// first: a task can switch away partway.
    pub showing: Vec<ObjRef>,
}

impl<'a> Task<'a> {
    pub(super) fn new(name: &str, stack: Vec<Frame<'a>>, stack_bytes: u64) -> Self {
        Task {
            stack,
            stack_bytes,
            unwinding: None,
            state: State::Ready,
            resume: Resume::Go,
            budget: BUDGET,
            wait: 0,
            cancelled: None,
            scopes: Vec::new(),
            started_in: None,
            handle: None,
            closure: Value::Unit,
            name: name.to_string(),
            fails: None,
            joiners: Vec::new(),
            waits: Vec::new(),
            selected: None,
            shield: Default::default(),
            actor: None,
            handled: None,
            showing: Vec::new(),
        }
    }
}

/// Every task, the queue, the sleepers and the scopes.
pub(super) struct Sched<'a> {
    pub tasks: Vec<Task<'a>>,
    pub current: usize,
    pub ready: VecDeque<usize>,
    /// By wake time, then arrival: the task, its wait, and what the wait
    /// gives.
    pub sleepers: BTreeMap<(u64, u64), (usize, u32, Value)>,
    pub now: u64,
    pub seq: u64,
    pub scopes: Vec<super::interp_scopes::ScopeRec>,
    /// The runtime's draw among ready `select` arms, from its seed.
    pub pick: u64,
    /// How `main` ended, while the root scope's tasks finish.
    pub main_end: Option<Result<i32, Stop>>,
    /// The program's standard input, and how far it has been read.
    pub stdin: super::interp_input::Stdin,
}

impl<'a> Sched<'a> {
    /// The tasks scope `s` started.
    pub(super) fn scope_tasks(&self, s: usize) -> Vec<usize> {
        self.scopes[s].tasks.clone()
    }

    /// A scheduler running `main`, its frames the run's own.
    pub(super) fn new(stdin: Vec<u8>) -> Self {
        let mut main = Task::new("main", Vec::new(), 0);
        main.state = State::Running;
        Sched {
            tasks: vec![main],
            current: 0,
            ready: VecDeque::new(),
            sleepers: BTreeMap::new(),
            now: 0,
            seq: 0,
            scopes: vec![super::interp_scopes::ScopeRec::root()],
            pick: 0x9e37_79b9_7f4a_7c15,
            main_end: None,
            stdin: super::interp_input::Stdin::new(stdin),
        }
    }
}

impl<'a> Run<'a, '_> {
    /// The running task.
    pub(super) fn cur(&mut self) -> &mut Task<'a> {
        &mut self.sched.tasks[self.sched.current]
    }

    /// The current call gives `value`; control goes on at `next`.
    pub(super) fn complete(
        &mut self,
        dest: Local,
        next: BlockId,
        value: Value,
    ) -> Result<Flow, Stop> {
        let top = self
            .stack
            .last_mut()
            .expect("a call completes in a live frame");
        top.locals[dest.0 as usize] = value;
        top.block = next.0 as usize;
        Ok(Flow::Next)
    }

    /// Whether the running task unwinds at a pause or preemption point:
    /// it is cancelled, and not unwinding already.
    pub(super) fn cancel_due(&self) -> bool {
        let current = self.sched.current;
        if self.sched.tasks[current].cancelled.is_none() || self.shielded(current) {
            return false;
        }
        self.unwinding.is_none() || self.cut_off(current)
    }

    /// The running task waits; its wait's number.
    pub(super) fn park(&mut self, cancellable: bool) -> u32 {
        let task = self.cur();
        task.wait += 1;
        task.state = State::Waiting(cancellable);
        task.wait
    }

    /// `task` joins the back of the queue, to do `resume` first.
    pub(super) fn make_ready(&mut self, task: usize, resume: Resume) -> Result<(), Stop> {
        self.unwait(task)?;
        let t = &mut self.sched.tasks[task];
        t.state = State::Ready;
        t.resume = resume;
        self.sched.ready.push_back(task);
        Ok(())
    }

    /// Wakes `task` if it still waits, in wait `wait` when given.
    pub(super) fn wake(
        &mut self,
        task: usize,
        wait: Option<u32>,
        resume: Resume,
    ) -> Result<bool, Stop> {
        let t = &self.sched.tasks[task];
        if !matches!(t.state, State::Waiting(_)) || wait.is_some_and(|g| g != t.wait) {
            return Ok(false);
        }
        self.make_ready(task, resume)?;
        Ok(true)
    }

    /// Takes `task` out of every channel queue it waits in; a value it
    /// was sending is let go of.
    fn unwait(&mut self, task: usize) -> Result<(), Stop> {
        for chan in std::mem::take(&mut self.sched.tasks[task].waits) {
            let c = self.heap.chan(&chan)?;
            c.recvq.retain(|w| w.task != task);
            let (gone, kept) = std::mem::take(&mut c.sendq)
                .into_iter()
                .partition(|(w, _)| w.task == task);
            c.sendq = kept;
            for (_, value) in gone {
                self.heap.release(value)?;
            }
        }
        Ok(())
    }

    /// Wakes the senders a channel gone unread let go of.
    pub(super) fn drain_woken(&mut self) -> Result<(), Stop> {
        for w in std::mem::take(&mut self.heap.woken) {
            let value = w.arm.map_or(Value::Unit, |a| Value::Int(i128::from(a)));
            self.wake(w.task, Some(w.wait), Resume::Value(value))?;
        }
        Ok(())
    }

    /// The running task has paused, yielded or ended: the next ready one
    /// runs, the clock jumping to the earliest sleeper while none is.
    pub(super) fn switch(&mut self) -> Result<Flow, Stop> {
        self.drain_woken()?;
        let current = self.sched.current;
        let task = &mut self.sched.tasks[current];
        task.stack = std::mem::take(&mut self.stack);
        task.stack_bytes = self.stack_bytes;
        task.unwinding = self.unwinding.take();
        let next = loop {
            if let Some(next) = self.sched.ready.pop_front() {
                break next;
            }
            let Some(at) = self.next_time() else {
                let deadlock = "deadlock: every green thread is waiting";
                return Ok(Flow::End(Err(Stop::Panic(deadlock.into()))));
            };
            self.sched.now = at;
            // Deadlines and shields first: a sleeper they cancel wakes
            // to unwind.
            self.fire_times()?;
            while let Some(entry) = self.sched.sleepers.first_entry()
                && entry.key().0 <= at
            {
                let (task, wait, value) = entry.remove();
                self.wake(task, Some(wait), Resume::Value(value))?;
            }
        };
        self.sched.current = next;
        if next == 0 && self.sched.main_end.is_some() {
            return self.main_end();
        }
        let task = &mut self.sched.tasks[next];
        task.state = State::Running;
        self.stack = std::mem::take(&mut task.stack);
        self.stack_bytes = task.stack_bytes;
        self.unwinding = task.unwinding.take();
        let resume = std::mem::replace(&mut task.resume, Resume::Go);
        // An actor between messages has no frames: its loop is here.
        if self.stack.is_empty() && task.actor.is_some() {
            return self.actor_resume(resume);
        }
        match resume {
            Resume::Go => Ok(Flow::Next),
            Resume::Value(value) => {
                let (dest, next) = self.waiting_call()?;
                self.complete(dest, next, value)
            }
            Resume::Turn if self.cancel_due() => Ok(Flow::Cancel),
            Resume::Turn => self.step_past(),
            Resume::Redo => self.redo(),
            Resume::Cancel => Ok(Flow::Cancel),
            Resume::Panic(message) => Err(Stop::Panic(message)),
        }
    }

    /// The destination and next block of the call the running task is in.
    fn waiting_call(&self) -> Result<(Local, BlockId), Stop> {
        let top = self.stack.last().expect("a waiting task has a frame");
        match &top.body.blocks[top.block].terminator {
            Terminator::Call { dest, next, .. } => Ok((*dest, *next)),
            other => Err(Stop::Bug(format!("a task waiting at {other:?}"))),
        }
    }

    /// Runs the runtime call the running task waited in again.
    fn redo(&mut self) -> Result<Flow, Stop> {
        let top = self.stack.last_mut().expect("a waiting task has a frame");
        let body = top.body;
        let Terminator::Call {
            callee: Callee::Runtime(op, _),
            args,
            dest,
            next,
            ..
        } = &body.blocks[top.block].terminator
        else {
            return Err(Stop::Bug(
                "a task redoing something not the runtime's".into(),
            ));
        };
        let values = (args.iter())
            .map(|a| read(top, &self.heap, a))
            .collect::<Result<Vec<_>, _>>()?;
        self.runtime(op, values, *dest, *next, true)
    }

    /// Steps past the tick or runtime call the running task is at, a
    /// call giving `()`.
    fn step_past(&mut self) -> Result<Flow, Stop> {
        let top = self.stack.last_mut().expect("a task steps in a live frame");
        match &top.body.blocks[top.block].terminator {
            Terminator::Tick { next } => {
                top.block = next.0 as usize;
                Ok(Flow::Next)
            }
            Terminator::Call { dest, next, .. } => self.complete(*dest, *next, Value::Unit),
            other => Err(Stop::Bug(format!("a task stepping past {other:?}"))),
        }
    }

    /// Lets every ready task run first, if any is.
    pub(super) fn yield_turn(&mut self) -> Result<Flow, Stop> {
        if self.sched.ready.is_empty() {
            return self.step_past();
        }
        self.make_ready(self.sched.current, Resume::Turn)?;
        Ok(Flow::Pause)
    }

    /// A preemption point: a spent turn gives way, as a yield does.
    pub(super) fn tick(&mut self, next: BlockId) -> Result<Flow, Stop> {
        let task = self.cur();
        task.budget -= 1;
        if task.budget > 0 {
            self.stack
                .last_mut()
                .expect("a tick runs in a live frame")
                .block = next.0 as usize;
            return Ok(Flow::Next);
        }
        task.budget = BUDGET;
        if self.cancel_due() {
            return Ok(Flow::Cancel);
        }
        self.yield_turn()
    }

    /// Runs the runtime's `op` on `args`; `again` when a waiting task
    /// runs it once more, past its first cancellation point.
    pub(super) fn runtime(
        &mut self,
        op: &Op,
        args: Vec<Value>,
        dest: Local,
        next: BlockId,
        again: bool,
    ) -> Result<Flow, Stop> {
        self.drain_woken()?;
        let point = !again && self.cancel_due();
        match op {
            Op::Yield | Op::Sleep | Op::Spawn { .. } | Op::Join | Op::Message { .. } if point => {
                Ok(Flow::Cancel)
            }
            Op::Yield => self.yield_turn(),
            Op::Sleep => match args[0] {
                Value::Int(ms) if ms > 0 => {
                    let wait = self.park(true);
                    let at = self
                        .sched
                        .now
                        .saturating_add(u64::try_from(ms).unwrap_or(u64::MAX));
                    self.sched.seq += 1;
                    let key = (at, self.sched.seq);
                    (self.sched.sleepers).insert(key, (self.sched.current, wait, Value::Unit));
                    Ok(Flow::Pause)
                }
                _ => self.yield_turn(),
            },
            Op::Spawn {
                name, fails, error, ..
            } => {
                if let Some(flow) = self.wait_for_room(&args[0])? {
                    return Ok(flow);
                }
                let fails = fails.then(|| error.clone());
                let handle = self.spawn(&args, name, fails)?;
                self.complete(dest, next, handle)
            }
            Op::Join => self.join(&args[0], dest, next),
            Op::Cancel | Op::Name => {
                let id = self.task_of(&args[0])?;
                let text: std::rc::Rc<str> = self.heap.text(&args[1])?.into();
                if *op == Op::Name {
                    self.sched.tasks[id].name = text.to_string();
                } else {
                    let why =
                        Value::Variant(super::interp_scopes::REQUESTED, vec![Value::Str(text)]);
                    self.cancel(id, why, None)?;
                }
                self.complete(dest, next, Value::Unit)
            }
            Op::ScopeEnter { .. }
            | Op::ScopeEnd
            | Op::ScopeLeave
            | Op::ScopeExit
            | Op::Remaining => self.scope_op(op, &args, dest, next),
            Op::ShieldEnter
            | Op::ShieldExit
            | Op::ShieldCaught
            | Op::ShieldLost
            | Op::ShieldEnd => self.shield_op(op, &args, dest, next),
            Op::ActorSpawn { .. } | Op::Message { .. } | Op::ActorStop { .. } => {
                self.actor_op(op, &args, dest, next)
            }
            Op::ShowEnter => {
                let Value::Obj(r) = args[0] else {
                    return Err(Stop::Bug("printing a box that isn't one".into()));
                };
                let fresh = !self.cur().showing.contains(&r);
                if fresh {
                    self.cur().showing.push(r);
                }
                self.complete(dest, next, Value::Bool(fresh))
            }
            Op::ShowLeave => {
                self.cur().showing.pop();
                self.complete(dest, next, Value::Unit)
            }
            Op::ReadLine | Op::ReadBytes => {
                let value = self.read_stdin(*op == Op::ReadLine);
                self.complete(dest, next, value)
            }
            // The interpreter writes each print out at once.
            Op::Flush => self.complete(dest, next, Value::Unit),
            Op::Debugging => self.complete(dest, next, Value::Bool(true)),
            // A program reaching the system is refused before it runs.
            Op::Os(name) => Err(Stop::Bug(format!("`$os.{name}` reached the interpreter"))),
            Op::HeldPut | Op::HeldGet => Err(Stop::Bug(
                "a value held for C reached the interpreter".into(),
            )),
            // Only a test executable skips, and it is compiled, never run here.
            Op::TestSkip => Err(Stop::Bug("`skip` reached the interpreter".into())),
            _ => self.chan_op(op, args, dest, next, again),
        }
    }
}
