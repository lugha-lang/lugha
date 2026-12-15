## FEATURE: The experimental MIR lowers scopes, tasks and channels, and its interpreter runs green threads as the runtime does on one worker: `scope s { … }` with its failure rules, `s.spawn`, `join`, `cancel`, `name`, channels (`Chan<T>.new`, `unbounded`, `send`, `try_send`, `recv`, `try_recv`, `close`, `for x of rx`), `select`, `task.sleep`, `task.yield_now`, preemption, cancellation and deadlock. This becomes milestone 349.

## OBJECTIVE
Tasks and channels are now the MIR's biggest gap: 110 program cases stop at one.
- 33 of those use actors.
- 17 more use deadlines, a clock, `shield`, `pinned`, `limit`, `merge` or rings.

The other 60 or so need only what this PRP lowers. Most of them sit in `concurrency/green_threads`, `scopes`, `channels`, `deadlock` and `scope_policies`.

`tests/programs` runs every case on one worker thread (`LUGHA_WORKERS=1`). There, the runtime's order is fixed, and the expected outputs depend on it. So the interpreter must switch tasks exactly where and in the order the runtime does.

This program, from `concurrency/` patterns, shows the whole of it:

```lugha
import std.task;

fun produce(tx: Sender<i64>, n: i64) {
    for i in 0..n {
        tx.send(i);
    }
    tx.close();
}

fun square(x: i64): i64 = x * x;

fun fail(): i64 {
    task.sleep(5);
    panic("boom");
}

fun main(console: Console) {
    let total = scope s {
        let (tx, rx) = Chan<i64>.new(1);
        s.spawn(produce(tx, 4));
        let t = s.spawn(square(7));
        let mut sum = 0;
        for x of rx {
            console.println("got {x}");
            sum += x;
        }
        sum + t.join().unwrap()
    };
    console.println(total.debug());
    let r = scope s {
        s.spawn(fail());
        task.sleep(100);
        console.println("never");
    };
    match r {
        .Ok(_) => console.println("ok"),
        .Err(f) => console.println("{f.task} failed"),
    }
    let (tx, rx) = Chan<string>.new(0);
    let picked = scope s {
        s.spawn(fun() { task.yield_now(); tx.send("late"); }());
        select {
            v = rx.recv() => v,
            after(50) => None,
        }
    };
    console.println(picked.debug());
    let (_, never) = Chan<i64>.new(0);
    console.println("waiting");
    never.recv();
}
```

Compiled with one worker (`LUGHA_WORKERS=1`), it prints the following, then `panic: deadlock: every green thread is waiting` on stderr, and exits 101. Through the interpreter it must do the same:

```
got 0
got 1
got 2
got 3
Ok(55)
fail failed
Ok(Some("late"))
waiting
```

## CONTEXT
- **Spec §4, Tasks and channels:**
  - `Task`, `Sender`, `Receiver` and `Scope` are shared handles.
  - `join` gives `Result<V, Stopped>`, `cancel(why)` stops a task, and `name(text)` names it.
  - The channel calls' table: `new(n)` (with `0`, each send waits for a receiver), `unbounded`, `send` (panics when closed), `try_send`, `close` (twice panics), `recv`, `try_recv`, and `for x of rx`.
  - Once no `Receiver` is left, the channel is *unread*.
  - `select`'s arms: `recv`, `send`, `after` and `default`.
- **Spec §5, Scopes, `spawn` and `select`:**
  - A scope waits for its tasks.
  - The first failure (a task's panic or `Err`, or a panic in the body) cancels the rest with `.SiblingFailed` and becomes the scope's `Err`.
  - Leaving the body early cancels with `.Parent`.
  - An `independent` scope only reports a failure, to stderr.
  - Cancelling is invisible: a task unwinds at its next pause or preemption point, running its `defer`s.
  - `s.spawn(f(a, b))` evaluates `a` and `b` in the spawning task, which goes on.
  - The root scope's tasks finish once `main` returns.
- **The runtime on one worker:**
  - `runtime/tasks/runq.c`: one first-in, first-out queue.
  - `spawn.c`: a spawned task joins the back of the queue and the spawner keeps running. `yield` and `sleep(0)` let every ready task run first. Preemption is a countdown of 4096 (`TASK_BUDGET`) that generated code decrements at every function entry and loop turn, in a program that spawns (`codegen/tasks.rs`).
  - `channels/chans.c`:
    - Waiting senders and receivers queue first in, first out.
    - A send hands its value to the first waiting receiver if there is one, else into the buffer, else it waits. A receive takes from the buffer, refilling from the first waiting sender, else straight from a waiting sender, else it waits.
    - Whoever is woken joins the back of the run queue, and the waker goes on.
    - Every send, receive and join is a cancellation point.
  - `deadlock.c`: with nothing ready and no sleeper, the program ends with `panic: deadlock: every green thread is waiting` and exit 101.
- **Codegen:**
  - `codegen/task_scopes.rs`: a scope is enter, body, end and exit. An unwind in the body is caught at the scope, which runs the body's `defer`s.
  - `codegen/tasks.rs`: a spawned call is a closure whose arguments become hidden captures.
  - `codegen/select.rs`: a table of cases, then a switch on the index the runtime picks.
- **MIR today:** closures and their environments (PRP-363), unwinding with cleanup blocks, and `mut` lending.

## REQUIREMENTS
1. **Types:** `Task<T>`, `Scope`, `Sender<T>` and `Receiver<T>` are MIR types (`Ty::Task`, `Ty::Scope`, `Ty::Sender`, `Ty::Receiver`). Each is a counted handle, except `Scope`, which lives only while its scope runs.
2. **Runtime calls:** every operation that may pause or switch tasks is a `Call` terminator to a runtime operation, `Callee::Runtime(Op)`, printed `call rt.send(_3, _4)`. The operations:
   - `chan_new`, `chan_unbounded`, `send`, `try_send`, `recv`, `try_recv`, `close`
   - `spawn`, `join`, `cancel`, `name`
   - `sleep`, `yield`
   - `scope_enter`, `scope_end`, `scope_exit`
   - `select`

   `task.sleep` and `task.yield_now` from `std.task` lower to `rt.sleep` and `rt.yield`.
3. **Spawning:**
   - `s.spawn(f(a, b))` lowers the closure the parser wraps the call in, with its arguments as captures, as codegen does.
   - `rt.spawn(s, closure)` gives the `Task`.
   - The task runs the closure's body with its own frame stack. Its result, or how it stopped, is kept for `join`.
   - A task's name is the called function's simple name.
4. **Scopes:**
   - `scope s { body }` is `rt.scope_enter` (taking `independent`, the one setting in scope here), then the body, then `rt.scope_end` (waiting for the tasks), the body's `defer`s, and `rt.scope_exit`, which gives the `Result<T, Failure>`.
   - A panic in the body is caught at the scope, as codegen catches it. Its cleanup blocks run the body's `defer`s and releases, then end in a new terminator, `Catch { scope, next }`, instead of `resume`.
   - Leaving the body early cancels the tasks with `.Parent` and waits for them.
   - The root scope that `main` may take waits for its tasks after `main` returns.
5. **Failure, all-or-nothing:**
   - The first failure (a task's panic, a task's `Err`, or the body's panic) is recorded with its task's name.
   - Every other task of the scope, and the body, are cancelled with `.SiblingFailed`.
   - A cancelled task unwinds at its next pause point or preemption point, running its cleanup blocks, with no output.
   - An `independent` scope instead reports the failure (`task \`name\` panicked: …`) and goes on, and `join` sees `.Failed` or `.Panicked`.
6. **Channels:** exactly the runtime's rules above. That covers:
   - the waiting queues and the waking order;
   - a buffer of `n` (`0` meaning a hand-over);
   - unbounded channels;
   - close, with what is buffered still received, then `None`;
   - `send` on a closed channel panicking;
   - the unread channel once no `Receiver` is left.

   A value crosses as a copy: the receiver gets its own holder.
7. **`select`:**
   - Arms are tried in written order; the first ready one runs.
   - Otherwise `default` runs if there is one. Otherwise the task waits on every arm, and the first to fire wins.
   - `after ms` fires on the interpreter's clock.
   - `rt.select` gives the arm's index, and a `recv` arm's value goes to its own local. A switch on the index picks the arm.
8. **Time:**
   - The interpreter keeps its own clock, starting at 0. `sleep(ms)` wakes a task at `now + ms`.
   - When nothing is ready, the clock jumps to the earliest sleeper. Sleepers due at the same moment wake in the order they slept.
   - Compiled runs use the real clock, so a case whose output depends on how long code takes to run, rather than on the sleeps, may differ.
9. **Preemption:**
   - In a program that spawns, each body's first block and each loop's back edge end in a new terminator, `Tick { next }`.
   - The interpreter counts it against the running task's budget of 4096. At zero it resets the budget and sends the task to the back of the queue, as a yield does.
   - A `Tick` is also a cancellation point.
10. **Deadlock:** with nothing ready and no sleeper, the run ends as a compiled one does, with exit 101.
11. **Out of scope:**
    - Actors.
    - Deadlines (`within`, `until`, `remaining`), `shield`, `pinned` and `limit`.
    - `independent(f)` with a handler.
    - Rings and `merge`.
    - `Clock`.
    - Sockets.
    - Panic messages on stderr.

    Each stays unsupported, named in the gap list.

## DESIGN
- **New files:**
  - `lower_tasks.rs`: scopes, spawn, task methods, and `sleep`/`yield`.
  - `lower_channels.rs`: the channel calls, `for x of rx` and `select`.
  - `interp_tasks.rs`: tasks, the run queue, the clock, scopes and cancellation.
  - `interp_chans.rs`: channels and `select`.
- **`Run` becomes a scheduler.**
  - It holds every task (a frame stack, a state, a budget), a first-in, first-out queue of ready tasks, sleepers ordered by wake time and then by arrival, and the scopes.
  - The loop runs the front task's blocks until it pauses, finishes or is preempted.
  - A pause records what the task waits on, then switches. Waking it puts it at the back of the queue.
  - `main`'s task is the first.
- **Cancellation reuses unwinding.**
  - At a pause or preemption point, a task marked cancelled starts unwinding as a panic does, flagged as a cancellation.
  - The flag means nothing is reported, and the cleanup runs its `defer`s.
  - A panic while cancelled ends the program, as a second panic does.
- **Counting:**
  - `send` keeps a holder of the value it sends. `recv` gives the receiver a holder.
  - A channel lets go of what it buffers when its last holder goes.
  - A task keeps its closure's environment until it finishes, and its result until its last handle goes.
  - The leak check at the end counts what every task left.
- **The verifier:**
  - `Catch` is a block's end, like `goto`, reached only from cleanup.
  - `Tick` is like `goto`.
  - A runtime call's operands are read like a call's.

My calls, for review:
- **One PRP, built in two steps on one branch.** First tasks, scopes, `sleep`, `yield`, preemption and deadlock; then channels and `select`. Without channels almost no case can finish, so the steps only pay off together.
- **Runtime operations as calls,** not a new statement per operation. Every one of them may pause, and a pause has to end a block so the interpreter can switch tasks there. That's exactly what a `Call` terminator is, and it's what codegen does: calls into `lugha_rt_`.
- **Preemption as a visible `Tick`,** in programs that spawn only. A program whose output depends on when a busy task gives way then gives the same output in the MIR. Leaving it out would make such cases differ silently, and putting it in the printout shows where the switches can happen.
- **A virtual clock.** Real time would make the interpreter's runs vary from run to run. The cases' sleeps are chosen far apart for the same reason, so the order they give matches compiled runs.
- **Actors and deadlines stay out.** They are each about as large as this PRP, and they build on it.

## CHANGES DURING THE BUILD
- **Splits first:** `print.rs`'s tests moved to `print_tests.rs`, and `lower.rs`'s type functions to `lower_types.rs`. `interp_tasks.rs` passed 500 lines, so starting, joining and ending a task moved to `interp_spawn.rs`.
- **Helpers shared with codegen:** `task_name`, `evaluated_first` and `computed` moved from `codegen/tasks.rs` to `ast/expr.rs`, so the MIR names a spawned task and orders its arguments as codegen does, without reading codegen.
- **A receiving end lives to its block's end.** The counting pass released an unused `rx` right after its `let`, which made the channel unread, so `try_send` said `Closed` where compiled code says `Full` (`channels/trying.la`). Lowering now reads every bound `Receiver` at its block's end, as compiled code keeps a local until then.
- **The root scope is in:** `main(console: Console, root: Scope)` is handed scope 0; after `main` returns, the program waits for the root scope's tasks, and a failed root task ends it with 101.
- **`Op::Received`** reads the value a `select` arm took, and a `Redo` resume re-runs a runtime call woken without a value (a joiner, a sender given room), so each call keeps one place in its block.
- **A clock of its own:** the interpreter's clock jumps to the earliest sleeper when nothing is ready, so `sleep` and `after` cost no real time and give the same order every run.
- **Interface values in debug shapes:** `join().unwrap()` builds `Stopped`'s debug form for its panic message, which holds an `Error`. Shapes now carry `Ty::Interface`, and the interpreter panics if one is ever shown, which only `unwrap`'s panic reaches.
- **Verifier rule:** a `catch` that control reaches other than by unwinding is `CatchNotUnwinding`.
- **Known difference:** a caught panic's message in compiled code ends ` at file:line:col`; the interpreter's has no location yet (it is in TODO, with stderr). No case that lowers prints one.
- **Results:** 221 of 498 cases lower, up from 170, and all 221 match. The rest of the task cases stop at actors (28), `within` (5), rings, `shield` and `limit`, which are left for later. 118 MIR unit tests pass, 8 of them new, plus the OBJECTIVE program in `tests/mir.rs`.

## TESTS
- **Interpreter:**
  - The OBJECTIVE program: the same output and exit 101.
  - A task joined twice.
  - `cancel` with the reason seen by `join`.
  - A spawned task's `Err` failing its scope.
  - An `independent` scope going on after a panic, with `join` seeing `.Panicked`.
  - An early `return` from a scope's body cancelling its tasks with `.Parent`.
  - A cancelled task's `defer` running.
  - A busy loop preempted so another task prints between its turns, checked against compiled output with one worker.
- **Channels:**
  - A hand-over (`new(0)`) waking in the runtime's order.
  - A buffer filling and a sender waiting.
  - `close` with buffered values still received, then `None`.
  - `send` on a closed channel panicking.
  - `try_send` and `try_recv` in each of their outcomes.
  - An unread channel dropping what it's sent.
  - `select` with `default`, with `after`, and with a `send` arm.
- **Counting:**
  - Strings sent through a channel and buffered when the program ends, freed.
  - A task's result kept until its last handle goes.
- **Verifier:** a `Catch` outside cleanup is rejected; a runtime call reading an unassigned local is rejected.
- **Printer:** `call rt.spawn(_2, _5)`, `call rt.recv(_7)`, `tick -> bb3`, `catch _2 -> bb9`, `fun main.0(_1: env main.0): i64`.
- **`tests/mir.rs`:** more cases lower than the 170 today, and every lowered case matches.

All expectations are checked first against compiled lughac runs with `LUGHA_WORKERS=1`.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- The OBJECTIVE program prints what the compiled program prints with one worker, and exits the same way, through the interpreter.
- Every MIR file stays at or under 500 lines; `lower.rs`, `print.rs` and `interp.rs`, near the limit, are split first if they need to grow.
