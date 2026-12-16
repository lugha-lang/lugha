//! Actors in the interpreter, as the runtime runs them. An actor is a task
//! of the scope that started it, with no frames of its own between
//! messages: it takes messages from its mailbox one at a time and runs
//! each one's body on its state, which a `mut self` body changes in place.
//! A call queues a message and waits for the result; a cast queues one
//! and goes on; both wait while the mailbox holds its limit. `stop` is a
//! message too, queued past the limit. The scope stops its actors once
//! its other tasks are done, and cancels them with them. However an actor
//! ends, its waiting callers and queued messages learn it: a call then
//! panics in the caller, naming where it was made.

use std::collections::VecDeque;

use super::interp::{Flow, Frame, Run, Stop, Value, find, frame};
use super::interp_heap::Contents;
use super::interp_tasks::{Outcome, Resume, State, Task};
use super::{BlockId, Local, Op};

/// How an actor is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Running,
    Stopped,
    Panicked,
}

/// A queued message: the body to run (`None` for `stop`), its arguments,
/// held until it has run, and the caller waiting for its result, with its
/// wait and where it called.
struct Mail {
    body: Option<String>,
    args: Vec<Value>,
    mutates: bool,
    caller: Option<(usize, u32, String)>,
}

/// An actor's record, held by its task.
pub(super) struct Actor {
    name: String,
    /// Its state, once built; out while a `mut self` body has it.
    state: Option<Value>,
    mail: VecDeque<Mail>,
    /// How many messages may wait, and how many do (`stop` not counted).
    capacity: u64,
    queued: u64,
    /// Senders waiting for room, with their waits.
    room: Vec<(usize, u32)>,
    /// The actor's own wait for mail, while it is idle.
    idle: Option<u32>,
    /// The message being handled.
    handling: Option<Mail>,
    pub status: Status,
    /// Whether its scope has queued its `stop`.
    stopping: bool,
}

impl Run<'_, '_> {
    /// An actor's operation: starting one, a message, `stop`.
    pub(super) fn actor_op(
        &mut self,
        op: &Op,
        args: &[Value],
        dest: Local,
        next: BlockId,
    ) -> Result<Flow, Stop> {
        let handle = match op {
            Op::ActorSpawn {
                name,
                mailbox,
                build,
            } => self.actor_spawn(args, name, *mailbox, *build)?,
            Op::Message {
                body,
                waits,
                mutates,
                at,
            } => {
                let id = self.actor_of(&args[0])?;
                self.alive(id, at)?;
                let actor = self.actor(id)?;
                if actor.queued >= actor.capacity {
                    let wait = self.park(true);
                    let current = self.sched.current;
                    self.actor(id)?.room.push((current, wait));
                    return Ok(Flow::Pause);
                }
                for arg in &args[1..] {
                    self.heap.retain(arg)?;
                }
                let caller = waits.then(|| (self.sched.current, self.park(false), at.clone()));
                let mail = Mail {
                    body: Some(body.clone()),
                    args: args[1..].to_vec(),
                    mutates: *mutates,
                    caller,
                };
                self.actor(id)?.queued += 1;
                self.post(id, mail)?;
                if *waits {
                    return Ok(Flow::Pause);
                }
                Value::Unit
            }
            Op::ActorStop { at } => {
                let id = self.actor_of(&args[0])?;
                self.alive(id, at)?;
                self.post_stop(id)?;
                Value::Unit
            }
            other => return Err(Stop::Bug(format!("an actor's {other:?}"))),
        };
        self.complete(dest, next, handle)
    }

    /// Starts an actor in the scope `args[0]`, its state `args[1]`, or
    /// built by running the closure `args[1]` first: its handle.
    fn actor_spawn(
        &mut self,
        args: &[Value],
        name: &str,
        capacity: u64,
        build: bool,
    ) -> Result<Value, Stop> {
        let Value::Int(scope) = args[0] else {
            return Err(Stop::Bug(format!("an actor in {:?}", args[0])));
        };
        let scope = scope as usize;
        let id = self.sched.tasks.len();
        let given = args[1].clone();
        self.heap.retain(&given)?;
        let (stack, bytes, state) = match (&given, build) {
            (Value::Fun(code, env), true) => {
                let body = find(self.bodies, code);
                let env = env.map_or(Value::Unit, Value::Obj);
                (vec![frame(body, vec![env])], body.frame_bytes, None)
            }
            (_, false) => (Vec::new(), 0, Some(given.clone())),
            (other, true) => return Err(Stop::Bug(format!("an actor built by {other:?}"))),
        };
        let mut task = Task::new(name, stack, bytes);
        task.started_in = Some(scope);
        // Its task's own handle, which nobody joins.
        task.handle = match self.heap.alloc(Contents::Task(id, None)) {
            Value::Obj(r) => Some(r),
            _ => unreachable!("`alloc` gives an object"),
        };
        if build {
            task.closure = given;
        }
        task.actor = Some(Box::new(Actor {
            name: name.to_string(),
            state,
            mail: VecDeque::new(),
            capacity,
            queued: 0,
            room: Vec::new(),
            idle: None,
            handling: None,
            status: Status::Running,
            stopping: false,
        }));
        self.sched.tasks.push(task);
        self.sched.ready.push_back(id);
        self.sched.scopes[scope].actors += 1;
        self.task_started(scope, id)?;
        Ok(self.heap.alloc(Contents::Actor(id)))
    }

    /// The task of the actor `handle` reaches.
    fn actor_of(&self, handle: &Value) -> Result<usize, Stop> {
        match handle {
            Value::Obj(r) => match self.heap.get(*r)? {
                Contents::Actor(id) => Ok(*id),
                other => Err(Stop::Bug(format!("a handle that is {other:?}"))),
            },
            other => Err(Stop::Bug(format!("a handle that is {other:?}"))),
        }
    }

    /// Task `id`'s actor record.
    fn actor(&mut self, id: usize) -> Result<&mut Actor, Stop> {
        (self.sched.tasks[id].actor.as_deref_mut())
            .ok_or_else(|| Stop::Bug(format!("task {id} is no actor")))
    }

    /// Panics, as sent from `at`, unless actor `id` runs.
    fn alive(&mut self, id: usize, at: &str) -> Result<(), Stop> {
        let actor = self.actor(id)?;
        match actor.status {
            Status::Running => Ok(()),
            status => Err(Stop::Panic(ended(&actor.name, status, at))),
        }
    }

    /// Queues `mail` for actor `id`, waking it if it is idle.
    fn post(&mut self, id: usize, mail: Mail) -> Result<(), Stop> {
        let actor = self.actor(id)?;
        actor.mail.push_back(mail);
        if let Some(wait) = actor.idle.take() {
            self.wake(id, Some(wait), Resume::Redo)?;
        }
        Ok(())
    }

    /// Queues `stop` for actor `id`, past its mailbox's limit.
    fn post_stop(&mut self, id: usize) -> Result<(), Stop> {
        let mail = Mail {
            body: None,
            args: Vec::new(),
            mutates: false,
            caller: None,
        };
        self.post(id, mail)
    }

    /// The scope `s`'s other tasks are done: each actor it still runs
    /// stops after its queued mail.
    pub(super) fn stop_actors(&mut self, s: usize) -> Result<(), Stop> {
        let tasks = self.sched.scope_tasks(s);
        for id in tasks {
            let task = &mut self.sched.tasks[id];
            if task.state == State::Done {
                continue;
            }
            if let Some(actor) = task.actor.as_deref_mut()
                && actor.status == Status::Running
                && !actor.stopping
            {
                actor.stopping = true;
                self.post_stop(id)?;
            }
        }
        Ok(())
    }

    /// The running actor, with no frames, runs on: it was cancelled while
    /// idle, or takes its next message.
    pub(super) fn actor_resume(&mut self, resume: Resume) -> Result<Flow, Stop> {
        match resume {
            Resume::Cancel => self.task_done(Outcome::Cancelled),
            _ => self.actor_next(),
        }
    }

    /// The running actor's next message: its body starts on the state, or
    /// the actor waits for one, or `stop` ends it.
    fn actor_next(&mut self) -> Result<Flow, Stop> {
        if self.cancel_due() {
            return self.task_done(Outcome::Cancelled);
        }
        let current = self.sched.current;
        let bodies = self.bodies;
        let actor = self.actor(current)?;
        let Some(mail) = actor.mail.pop_front() else {
            let wait = self.park(true);
            self.actor(current)?.idle = Some(wait);
            return Ok(Flow::Pause);
        };
        let Some(body) = &mail.body else {
            return self.task_done(Outcome::Returned(Value::Unit));
        };
        actor.queued -= 1;
        let state = match mail.mutates {
            true => actor.state.take(),
            false => actor.state.clone(),
        };
        let state = state.ok_or_else(|| Stop::Bug("an actor without its state".into()))?;
        let body = find(bodies, body);
        let args = std::iter::once(state)
            .chain(mail.args.iter().cloned())
            .collect();
        let room = std::mem::take(&mut actor.room);
        actor.handling = Some(mail);
        for (task, wait) in room {
            self.wake(task, Some(wait), Resume::Redo)?;
        }
        self.stack_bytes = body.frame_bytes;
        self.stack.push(frame(body, args));
        Ok(Flow::Next)
    }

    /// The running actor's frame returned `value`: a message's result,
    /// for its caller, or the state its build made.
    pub(super) fn actor_returned(&mut self, done: &Frame, value: Value) -> Result<Flow, Stop> {
        let current = self.sched.current;
        let actor = self.actor(current)?;
        match actor.handling.take() {
            Some(mail) => {
                if mail.mutates {
                    actor.state = Some(done.locals[1].clone());
                }
                for arg in mail.args {
                    self.heap.release(arg)?;
                }
                match mail.caller {
                    Some((task, wait, _)) => {
                        self.wake(task, Some(wait), Resume::Value(value))?;
                    }
                    None => self.heap.release(value)?,
                }
            }
            None => actor.state = Some(value),
        }
        self.actor_next()
    }

    /// The running actor's handler unwound past its frame: a `mut self`
    /// body gives its state back first.
    pub(super) fn actor_unwound(&mut self, done: &Frame) {
        let current = self.sched.current;
        if let Some(actor) = self.sched.tasks[current].actor.as_deref_mut()
            && let Some(mail) = &actor.handling
            && mail.mutates
        {
            actor.state = Some(done.locals[1].clone());
        }
    }

    /// The running task, an actor, has ended (`panicked` or stopped): its
    /// state goes, and its callers and queued messages learn it.
    pub(super) fn actor_ended(&mut self, panicked: bool) -> Result<(), Stop> {
        let current = self.sched.current;
        let Some(actor) = self.sched.tasks[current].actor.as_deref_mut() else {
            return Ok(());
        };
        actor.status = if panicked {
            Status::Panicked
        } else {
            Status::Stopped
        };
        let (name, status) = (actor.name.clone(), actor.status);
        let state = actor.state.take();
        let mail: Vec<Mail> = actor
            .handling
            .take()
            .into_iter()
            .chain(actor.mail.drain(..))
            .collect();
        let room = std::mem::take(&mut actor.room);
        actor.idle = None;
        if let Some(scope) = self.sched.tasks[current].started_in {
            self.sched.scopes[scope].actors -= 1;
        }
        if let Some(state) = state {
            self.heap.release(state)?;
        }
        for mail in mail {
            for arg in mail.args {
                self.heap.release(arg)?;
            }
            if let Some((task, wait, at)) = mail.caller {
                let why = ended(&name, status, &at);
                self.wake(task, Some(wait), Resume::Panic(why))?;
            }
        }
        // Each looks again, and panics.
        for (task, wait) in room {
            self.wake(task, Some(wait), Resume::Redo)?;
        }
        Ok(())
    }
}

/// A caller's panic for an actor that ended as `status`.
fn ended(name: &str, status: Status, at: &str) -> String {
    let what = match status {
        Status::Panicked => "panicked",
        _ => "has stopped",
    };
    format!("actor `{name}` {what}{at}")
}

#[cfg(test)]
#[path = "actors_tests.rs"]
mod tests;
