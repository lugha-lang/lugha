//! Channels and `select` in the interpreter, by the runtime's rules. A
//! send hands its value to the first waiting receiver, else buffers it,
//! else waits; a receive takes from the buffer (refilled from the first
//! waiting sender), else from a waiting sender, else gets `None` once the
//! channel is closed, else waits. Whoever is woken joins the back of the
//! queue, and the waker goes on. Once its receiving end is gone, a channel
//! is unread: it drops what it buffers and what is sent to it. A `select`
//! takes one of its ready arms by the runtime's draw, else its `default`,
//! else waits on every arm, the first to fire winning.

use std::collections::VecDeque;

use super::interp::{Flow, Run, Stop, Value};
use super::interp_heap::Contents;
use super::interp_tasks::Resume;
use super::{Arm, BlockId, Local, Op};

/// `Option`'s, `TrySend`'s and `TryRecv`'s variants.
const NONE: u32 = 0;
const SOME: u32 = 1;
const SENT: u32 = 0;
const FULL: u32 = 1;
const SEND_CLOSED: u32 = 2;
const READY: u32 = 0;
const EMPTY: u32 = 1;
const RECV_CLOSED: u32 = 2;

/// What `select` gives for its `default` and its `after`.
const DEFAULT_ARM: i128 = -1;
const TIMED_OUT: i128 = -2;

/// A task waiting in a channel's queue: in its wait `wait`, for a
/// `select`'s arm `arm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Waiter {
    pub task: usize,
    pub wait: u32,
    pub arm: Option<u32>,
}

/// A channel's buffer, queues and state.
#[derive(Debug, Clone, Default)]
pub(super) struct Chan {
    pub buf: VecDeque<Value>,
    cap: usize,
    unbounded: bool,
    closed: bool,
    pub unread: bool,
    pub recvq: VecDeque<Waiter>,
    /// Waiting senders, each holding the value it sends.
    pub sendq: VecDeque<(Waiter, Value)>,
}

/// How a send or receive went without waiting.
enum Done {
    Moved(Value),
    Closed,
    Unread,
    Blocked,
}

fn some(value: Value) -> Value {
    Value::Variant(SOME, vec![value])
}

impl Run<'_, '_> {
    /// Whether `w`'s task still waits in that wait.
    fn waits(&self, w: &Waiter) -> bool {
        let t = &self.sched.tasks[w.task];
        matches!(t.state, super::interp_tasks::State::Waiting(_)) && t.wait == w.wait
    }

    /// Wakes `w` from its wait on a channel: a `select` gives its arm and
    /// keeps what it received, a plain wait gives `value`.
    fn hand(&mut self, w: Waiter, value: Value, received: Option<Value>) -> Result<(), Stop> {
        let resume = match w.arm {
            Some(arm) => {
                self.sched.tasks[w.task].selected = received;
                Resume::Value(Value::Int(i128::from(arm)))
            }
            None => Resume::Value(value),
        };
        self.wake(w.task, Some(w.wait), resume)?;
        Ok(())
    }

    /// Sends `value` on `tx` without waiting: the channel holds it, or the
    /// waiter it went to.
    fn try_send(&mut self, tx: &Value, value: &Value) -> Result<Done, Stop> {
        let chan = self.heap.chan(tx)?;
        if chan.closed {
            return Ok(Done::Closed);
        }
        if chan.unread {
            return Ok(Done::Unread);
        }
        while let Some(r) = self.heap.chan(tx)?.recvq.pop_front() {
            if self.waits(&r) {
                self.heap.retain(value)?;
                self.hand(r, some(value.clone()), Some(some(value.clone())))?;
                return Ok(Done::Moved(Value::Unit));
            }
        }
        let chan = self.heap.chan(tx)?;
        if chan.unbounded || chan.buf.len() < chan.cap {
            chan.buf.push_back(value.clone());
            self.heap.retain(value)?;
            return Ok(Done::Moved(Value::Unit));
        }
        Ok(Done::Blocked)
    }

    /// The first waiting sender of `rx`'s channel still waiting, with its value.
    fn waiting_sender(&mut self, rx: &Value) -> Result<Option<(Waiter, Value)>, Stop> {
        while let Some((s, value)) = self.heap.chan(rx)?.sendq.pop_front() {
            if self.waits(&s) {
                return Ok(Some((s, value)));
            }
            self.heap.release(value)?;
        }
        Ok(None)
    }

    /// Receives from `rx` without waiting.
    fn try_recv(&mut self, rx: &Value) -> Result<Done, Stop> {
        if let Some(value) = self.heap.chan(rx)?.buf.pop_front() {
            if let Some((s, sent)) = self.waiting_sender(rx)? {
                self.heap.chan(rx)?.buf.push_back(sent);
                self.hand(s, Value::Unit, None)?;
            }
            return Ok(Done::Moved(value));
        }
        if let Some((s, sent)) = self.waiting_sender(rx)? {
            self.hand(s, Value::Unit, None)?;
            return Ok(Done::Moved(sent));
        }
        if self.heap.chan(rx)?.closed {
            return Ok(Done::Closed);
        }
        Ok(Done::Blocked)
    }

    /// A channel's operation, or `select`.
    pub(super) fn chan_op(
        &mut self,
        op: &Op,
        args: Vec<Value>,
        dest: Local,
        next: BlockId,
        again: bool,
    ) -> Result<Flow, Stop> {
        let point = !again && self.cancel_due();
        let value = match op {
            Op::ChanNew | Op::ChanUnbounded | Op::RingNew => {
                let cap = match args.first() {
                    Some(Value::Int(n)) if *op == Op::RingNew && *n < 1 => {
                        return Err(Stop::Panic("a ring holds at least one value".into()));
                    }
                    Some(Value::Int(n)) if *n < 0 => {
                        return Err(Stop::Panic("a channel's capacity can't be negative".into()));
                    }
                    Some(Value::Int(n)) => usize::try_from(*n).unwrap_or(usize::MAX),
                    _ => 0,
                };
                let chan = Chan {
                    cap,
                    unbounded: *op == Op::ChanUnbounded,
                    ..Chan::default()
                };
                let tx = self.heap.alloc(Contents::Chan(Box::new(chan)));
                self.heap.retain(&tx)?;
                let Value::Obj(r) = tx else {
                    unreachable!("`alloc` gives an object")
                };
                let rx = self.heap.alloc(Contents::Recv(r));
                Value::Parts(vec![tx, rx])
            }
            Op::Send | Op::Recv | Op::Select { .. } if point => return Ok(Flow::Cancel),
            Op::Send => match self.try_send(&args[0], &args[1])? {
                Done::Closed => return Err(Stop::Panic("send on a closed channel".into())),
                Done::Blocked => {
                    let wait = self.park(true);
                    let w = Waiter {
                        task: self.sched.current,
                        wait,
                        arm: None,
                    };
                    self.heap.retain(&args[1])?;
                    self.heap
                        .chan(&args[0])?
                        .sendq
                        .push_back((w, args[1].clone()));
                    self.cur().waits.push(args[0].clone());
                    return Ok(Flow::Pause);
                }
                _ => Value::Unit,
            },
            Op::TrySend { .. } => {
                let (tx, value) = (&args[0], &args[1]);
                match self.try_send(tx, value)? {
                    Done::Moved(_) => Value::Variant(SENT, Vec::new()),
                    done => {
                        self.heap.retain(value)?;
                        let how = if matches!(done, Done::Blocked) {
                            FULL
                        } else {
                            SEND_CLOSED
                        };
                        Value::Variant(how, vec![value.clone()])
                    }
                }
            }
            Op::Recv => match self.try_recv(&args[0])? {
                Done::Moved(value) => some(value),
                Done::Blocked => {
                    let wait = self.park(true);
                    let w = Waiter {
                        task: self.sched.current,
                        wait,
                        arm: None,
                    };
                    self.heap.chan(&args[0])?.recvq.push_back(w);
                    self.cur().waits.push(args[0].clone());
                    return Ok(Flow::Pause);
                }
                _ => Value::Variant(NONE, Vec::new()),
            },
            Op::TryRecv => match self.try_recv(&args[0])? {
                Done::Moved(value) => Value::Variant(READY, vec![value]),
                Done::Blocked => Value::Variant(EMPTY, Vec::new()),
                _ => Value::Variant(RECV_CLOSED, Vec::new()),
            },
            Op::Close => {
                self.close(&args[0])?;
                Value::Unit
            }
            Op::Received { .. } => self
                .cur()
                .selected
                .take()
                .ok_or_else(|| Stop::Bug("nothing received".into()))?,
            Op::Select {
                arms,
                after,
                default,
            } => return self.select(arms, *after, *default, &args, (dest, next)),
            other => return Err(Stop::Bug(format!("{other:?} as a channel's"))),
        };
        self.complete(dest, next, value)
    }

    /// `tx.close()`: waiting receivers get `None`, waiting senders panic.
    fn close(&mut self, tx: &Value) -> Result<(), Stop> {
        let chan = self.heap.chan(tx)?;
        if chan.closed {
            return Err(Stop::Panic("close of a closed channel".into()));
        }
        chan.closed = true;
        let receivers = std::mem::take(&mut chan.recvq);
        let senders = std::mem::take(&mut chan.sendq);
        for r in receivers {
            let none = Value::Variant(NONE, Vec::new());
            self.hand(r, none.clone(), Some(none))?;
        }
        for (s, value) in senders {
            self.heap.release(value)?;
            let panic = Resume::Panic("send on a closed channel".into());
            self.wake(s.task, Some(s.wait), panic)?;
        }
        Ok(())
    }

    /// Whether a `select` arm on `chan` could go on now.
    fn looks_ready(&self, arm: Arm, chan: &Value) -> Result<bool, Stop> {
        let &Value::Obj(mut r) = chan else {
            return Err(Stop::Bug(format!("a channel that is {chan:?}")));
        };
        if let Contents::Recv(c) = self.heap.get(r)? {
            r = *c;
        }
        let Contents::Chan(c) = self.heap.get(r)? else {
            return Err(Stop::Bug("a select arm without its channel".into()));
        };
        let room = match arm {
            Arm::Recv => !c.buf.is_empty() || c.sendq.iter().any(|(w, _)| self.waits(w)),
            Arm::Send => {
                c.unread
                    || c.unbounded
                    || c.buf.len() < c.cap
                    || c.recvq.iter().any(|w| self.waits(w))
            }
        };
        Ok(c.closed || room)
    }

    /// The runtime's draw: one of `n`.
    fn pick(&mut self, n: u64) -> u64 {
        let mut s = self.sched.pick;
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        self.sched.pick = s;
        s % n
    }

    /// `select`: a ready arm by the runtime's draw, else `default`, else a
    /// wait on every arm and the `after` timer.
    fn select(
        &mut self,
        arms: &[Arm],
        after: bool,
        default: bool,
        args: &[Value],
        (dest, next): (Local, BlockId),
    ) -> Result<Flow, Stop> {
        // Each arm's channel, and a send's value.
        let mut at = Vec::new();
        let mut i = 0;
        for arm in arms {
            at.push(i);
            i += if *arm == Arm::Send { 2 } else { 1 };
        }
        let mut ready = Vec::new();
        for (k, arm) in arms.iter().enumerate() {
            if self.looks_ready(*arm, &args[at[k]])? {
                ready.push(k);
            }
        }
        let start = match ready.len() {
            0 => None,
            n => Some(ready[self.pick(n as u64) as usize]),
        };
        for step in 0..start.map_or(0, |_| arms.len()) {
            let k = (start.unwrap_or(0) + step) % arms.len();
            let chan = &args[at[k]];
            let done = match arms[k] {
                Arm::Recv => self.try_recv(chan)?,
                Arm::Send => self.try_send(chan, &args[at[k] + 1])?,
            };
            match (arms[k], done) {
                (_, Done::Blocked) => continue,
                (Arm::Send, Done::Closed) => {
                    return Err(Stop::Panic("send on a closed channel".into()));
                }
                (Arm::Recv, Done::Moved(value)) => self.cur().selected = Some(some(value)),
                (Arm::Recv, _) => self.cur().selected = Some(Value::Variant(NONE, Vec::new())),
                (Arm::Send, _) => {}
            }
            return self.complete(dest, next, Value::Int(k as i128));
        }
        if default {
            return self.complete(dest, next, Value::Int(DEFAULT_ARM));
        }
        let wait = self.park(true);
        let task = self.sched.current;
        for (k, arm) in arms.iter().enumerate() {
            let chan = &args[at[k]];
            let w = Waiter {
                task,
                wait,
                arm: Some(k as u32),
            };
            match arm {
                Arm::Recv => self.heap.chan(chan)?.recvq.push_back(w),
                Arm::Send => {
                    let value = args[at[k] + 1].clone();
                    self.heap.retain(&value)?;
                    self.heap.chan(chan)?.sendq.push_back((w, value));
                }
            }
            self.cur().waits.push(chan.clone());
        }
        if after {
            let ms = match args[i] {
                Value::Int(ms) => u64::try_from(ms.max(0)).unwrap_or(u64::MAX),
                _ => return Err(Stop::Bug("an `after` without its time".into())),
            };
            self.sched.seq += 1;
            let key = (self.sched.now.saturating_add(ms), self.sched.seq);
            (self.sched.sleepers).insert(key, (task, wait, Value::Int(TIMED_OUT)));
        }
        Ok(Flow::Pause)
    }
}
