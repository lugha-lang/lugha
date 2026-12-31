//! The runtime's operations a body calls: each may pause its task, start
//! another or wake one, so each is a call ending its block, where the
//! interpreter can switch tasks. Operands are borrowed, as a function's
//! arguments are: what the runtime keeps (a value sent, a task's
//! closure) it holds itself.

/// An operation of the runtime's, called as `rt.name(…)`.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// `Chan<T>.new(n)`: `(capacity)`, giving `(Sender<T>, Receiver<T>)`.
    ChanNew,
    /// `Chan<T>.unbounded()`: `()`, giving the two ends.
    ChanUnbounded,
    /// `Ring<T>.new(n)`: `(slots)`, giving `(RingSender<T>, Receiver<T>)`:
    /// a channel of `n` places whose writing end only tries to send.
    RingNew,
    /// `tx.send(v)`: `(tx, v)`; waits while the channel is full.
    Send,
    /// `tx.try_send(v)`: `(tx, v)`, giving `TrySend<T>`; never waits.
    /// `ring` when `tx` is a ring's writing end, which compiled code
    /// sends through the ring's own call.
    TrySend { ring: bool },
    /// `rx.recv()`: `(rx)`, giving `Option<T>`, `None` once closed and empty.
    Recv,
    /// `rx.try_recv()`: `(rx)`, giving `TryRecv<T>`; never waits.
    TryRecv,
    /// `tx.close()`: `(tx)`.
    Close,
    /// `$os.held_put(v)`: `(v)`, giving the word of a handle C holds;
    /// the runtime's table keeps `v`.
    HeldPut,
    /// `$os.held_get(h)`: `(h)`, giving the value the table holds under
    /// `h`'s word; a released, made-up or other type's word panics.
    HeldGet,
    /// `(box)`, giving `false` when this task is already printing the box
    /// further out (a cycle), else `true`, the box then held as being
    /// printed: a `Ref`'s debug form, its contents printed in Lugha.
    ShowEnter,
    /// `()`: the box `ShowEnter` held last is printed.
    ShowLeave,
    /// `s.spawn(call)`: `(scope, closure)`, giving the `Task`. `name` is
    /// the task's until `name` renames it; `fails` when the call returns a
    /// `Result`, whose `Err` is the task's failure; `error`, the table
    /// that makes that error the `Error` that `join` gives, unless it is
    /// one already.
    Spawn {
        name: String,
        fails: bool,
        error: Option<String>,
        /// The scope is typed, `scope<E>`, so its failure holds the task's
        /// error as it is; compiled code needs to know as it spawns.
        typed: bool,
    },
    /// `s.spawn(Counter { … })`: `(scope, state)`, or, with `build`,
    /// `s.spawn(Counter.new(…))`: `(scope, closure)`, the closure making
    /// the state run first by the actor's own task. Gives the handle;
    /// `mailbox` messages may wait for it.
    ActorSpawn {
        name: String,
        mailbox: u64,
        build: bool,
    },
    /// A message: `(handle, args…)`, the body `body` run on the state by
    /// the actor; with `waits`, the caller waits for its result, else
    /// goes on. `mutates` when the body takes `mut self`. `at` is where
    /// it was sent, for the panic of a caller whose actor ended.
    Message {
        body: String,
        waits: bool,
        mutates: bool,
        at: String,
    },
    /// `a.stop()`: `(handle)`, after what is queued.
    ActorStop { at: String },
    /// `t.join()`: `(task)`, giving `Result<T, Stopped>`.
    Join,
    /// `t.cancel(why)`: `(task, why)`.
    Cancel,
    /// `t.name(text)`: `(task, text)`.
    Name,
    /// `task.sleep(ms)`: `(ms)`.
    Sleep,
    /// `task.yield_now()`: `()`.
    Yield,
    /// `$os.name(…)`: one of the system's calls the prelude's real
    /// capabilities make, by name, as `os_signature` types it. The
    /// interpreter runs none of them.
    Os(String),
    /// A scope starts, giving its handle; `name` is the scope's,
    /// `independent` when a task's failure doesn't fail it, and `typed`
    /// for `scope<E>`, whose failure holds a task's error as it is, where
    /// another scope's holds it as an `Error`. Its arguments: `limit`'s
    /// count, then `deadline`'s milliseconds, then `independent(f)`'s
    /// `f`, each when it has one.
    ScopeEnter {
        name: String,
        independent: bool,
        typed: bool,
        limit: bool,
        deadline: Option<Deadline>,
        handler: bool,
        /// `pinned`: the scope's tasks stay on the thread that entered
        /// it. The interpreter has one thread, so it changes nothing there.
        pinned: bool,
    },
    /// `s.remaining()`: `(scope)`, giving `Option<i64>`.
    Remaining,
    /// A shield's start: `(ms)`; cancellation is held off until its end
    /// or `ms` on, whichever is first.
    ShieldEnter,
    /// A shield's block ends, however it ends: `()`.
    ShieldExit,
    /// An unwind reached the shield's edge: `()`, giving `true` when the
    /// code after the shield runs: after the shield's cut-off, which gives
    /// back the unwind its task was in as the shield was entered. Any
    /// other unwind goes on past the shield, at once (`false`), or from
    /// `ShieldEnd`, where compiled code's runtime gives back the unwind it
    /// held, so compiled code always gives `true`.
    ShieldCaught,
    /// A shield with a value was left by an unwind: `()`, giving a stand-in
    /// of its type, never used. Where the shield was cut off, there is no
    /// value to go on with, and the run ends as for a panic while
    /// unwinding; any other unwind goes on past the shield.
    ShieldLost,
    /// Past the shield: `()`; a cancellation held meanwhile applies.
    ShieldEnd,
    /// The prelude's `read_line()`: `()`, giving `Result<Option<(i64,
    /// u8[])>, string>`: the next line of stdin's number, counted from 1,
    /// and its bytes without its `\n` (and a `\r` before it), `None` at the
    /// end. The real console's `read_line` checks it is UTF-8.
    ReadLine,
    /// `console.read_bytes()`: `()`, giving `Result<u8[], string>`:
    /// everything left on stdin.
    ReadBytes,
    /// `console.flush()`: `()`; writes out what standard output holds.
    Flush,
    /// Whether `debug(x)` prints: `()`, giving `bool`; false in compiled
    /// code at `-O2`, where a dependency's `debug` builds and prints nothing.
    Debugging,
    /// `skip(reason)` in a test: `(reason)`; the runtime ends the test
    /// as skipped, so the call never returns.
    TestSkip,
    /// The body ended: `(scope)`; waits for its tasks.
    ScopeEnd,
    /// The body is left early: `(scope)`; cancels its tasks, waits for
    /// them, and ends the scope.
    ScopeLeave,
    /// The scope ends: `(scope, value)` after its body's end, `(scope)`
    /// after a catch, giving `Result<T, Failure<E>>`. A cancellation from
    /// outside goes on unwinding from here.
    ScopeExit,
    /// `select { … }`: each channel arm's channel (and a send's value), in
    /// written order, then an `after`'s milliseconds; gives the index of
    /// the channel arm that ran, `-1` for `default`, `-2` for `after`.
    Select {
        arms: Vec<Arm>,
        after: bool,
        default: bool,
    },
    /// `()`, giving the `Option<T>` the `select` arm that just ran received.
    /// `arm` is the channel arm's number, as `Select` counts them.
    Received { arm: usize },
}

/// How a scope's deadline is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deadline {
    /// `within ms`: that many milliseconds on.
    Within,
    /// `until t`: at `t` milliseconds of the monotonic clock.
    Until,
}

/// A `select` arm that waits on a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arm {
    Recv,
    Send,
}

impl Op {
    /// The operation's name as the printer shows it: `rt.send`.
    pub fn name(&self) -> String {
        let name = match self {
            Op::ChanNew => "chan_new",
            Op::ChanUnbounded => "chan_unbounded",
            Op::RingNew => "ring_new",
            Op::Send => "send",
            Op::TrySend { ring: false } => "try_send",
            Op::TrySend { ring: true } => "ring_try_send",
            Op::Recv => "recv",
            Op::TryRecv => "try_recv",
            Op::Close => "close",
            Op::Spawn { name, .. } => return format!("rt.spawn<{name}>"),
            Op::ActorSpawn { name, build, .. } => {
                let build = if *build { " build" } else { "" };
                return format!("rt.actor_spawn<{name}{build}>");
            }
            Op::Message { body, waits, .. } => {
                let cast = if *waits { "" } else { " cast" };
                return format!("rt.message<{body}{cast}>");
            }
            Op::ActorStop { .. } => "actor_stop",
            Op::Join => "join",
            Op::Cancel => "cancel",
            Op::Name => "name",
            Op::Sleep => "sleep",
            Op::Yield => "yield",
            Op::ScopeEnter {
                name,
                independent,
                typed,
                limit,
                deadline,
                handler,
                pinned,
            } => {
                let word = match (independent, handler) {
                    (_, true) => " independent(f)",
                    (true, false) => " independent",
                    (false, false) => "",
                };
                let typed = if *typed { " typed" } else { "" };
                let limit = if *limit { " limit" } else { "" };
                let deadline = match deadline {
                    Some(Deadline::Within) => " within",
                    Some(Deadline::Until) => " until",
                    None => "",
                };
                let pinned = if *pinned { " pinned" } else { "" };
                return format!("rt.scope_enter<{name}{word}{typed}{limit}{deadline}{pinned}>");
            }
            Op::Os(name) => return format!("os.{name}"),
            Op::Remaining => "remaining",
            Op::ShieldEnter => "shield_enter",
            Op::ShieldExit => "shield_exit",
            Op::ShieldCaught => "shield_caught",
            Op::ShieldLost => "shield_lost",
            Op::ShieldEnd => "shield_end",
            Op::ReadLine => "read_line",
            Op::ReadBytes => "read_bytes",
            Op::Flush => "flush",
            Op::Debugging => "debugging",
            Op::TestSkip => "test_skip",
            Op::HeldPut => "held_put",
            Op::HeldGet => "held_get",
            Op::ShowEnter => "show_enter",
            Op::ShowLeave => "show_leave",
            Op::ScopeEnd => "scope_end",
            Op::ScopeLeave => "scope_leave",
            Op::ScopeExit => "scope_exit",
            Op::Select {
                arms,
                after,
                default,
            } => {
                let mut kinds: Vec<&str> = (arms.iter())
                    .map(|a| match a {
                        Arm::Recv => "recv",
                        Arm::Send => "send",
                    })
                    .collect();
                kinds.extend(after.then_some("after"));
                kinds.extend(default.then_some("default"));
                return format!("rt.select<{}>", kinds.join(", "));
            }
            Op::Received { arm } => return format!("rt.received<{arm}>"),
        };
        format!("rt.{name}")
    }
}
