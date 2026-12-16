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
    /// `tx.send(v)`: `(tx, v)`; waits while the channel is full.
    Send,
    /// `tx.try_send(v)`: `(tx, v)`, giving `TrySend<T>`; never waits.
    TrySend,
    /// `rx.recv()`: `(rx)`, giving `Option<T>`, `None` once closed and empty.
    Recv,
    /// `rx.try_recv()`: `(rx)`, giving `TryRecv<T>`; never waits.
    TryRecv,
    /// `tx.close()`: `(tx)`.
    Close,
    /// `s.spawn(call)`: `(scope, closure)`, giving the `Task`. `name` is
    /// the task's until `name` renames it; `fails` when the call returns a
    /// `Result`, whose `Err` is the task's failure; `error`, the table
    /// that makes that error the `Error` that `join` gives, unless it is
    /// one already.
    Spawn {
        name: String,
        fails: bool,
        error: Option<String>,
    },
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
    /// A scope starts, giving its handle; `name` is the scope's,
    /// `independent` when a task's failure doesn't fail it, and `typed`
    /// for `scope<E>`, whose failure holds a task's error as it is, where
    /// another scope's holds it as an `Error`.
    ScopeEnter {
        name: String,
        independent: bool,
        typed: bool,
    },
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
    Received,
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
            Op::Send => "send",
            Op::TrySend => "try_send",
            Op::Recv => "recv",
            Op::TryRecv => "try_recv",
            Op::Close => "close",
            Op::Spawn { name, .. } => return format!("rt.spawn<{name}>"),
            Op::Join => "join",
            Op::Cancel => "cancel",
            Op::Name => "name",
            Op::Sleep => "sleep",
            Op::Yield => "yield",
            Op::ScopeEnter {
                name,
                independent,
                typed,
            } => {
                let word = if *independent { " independent" } else { "" };
                let typed = if *typed { " typed" } else { "" };
                return format!("rt.scope_enter<{name}{word}{typed}>");
            }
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
            Op::Received => "received",
        };
        format!("rt.{name}")
    }
}
