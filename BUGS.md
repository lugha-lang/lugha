# BUGS — lugha

Known bugs that are understood but not fixed: what happens, why, and the ways to fix each one that have been weighed. When one is fixed, its entry moves to CHANGELOG.

---

## A channel holding its own receiver is never freed

**Status:** open, analysed 2026-11-22. Spec §7 ("Not freed") and CLAUDE.md's known issues state it.

### What happens

```
struct Msg { inbox: Receiver<Msg> }

fun leak() {
    let (tx, rx) = Chan<Msg>.unbounded();
    tx.send(Msg { inbox: rx });    // the channel now holds its own receiver
}                                  // tx and rx go out of scope: nothing is freed
```

`LUGHA_RC_REPORT=1` counts the channel, its receiving end and the message as live at exit, every time `leak` runs. The same happens through several channels: channel A buffering a `Receiver` of B while B buffers a `Receiver` of A.

### Why

```
1. after Chan.new                    counts
   tx ──► [chan]                     chan: 2 (tx, end)
   rx ──► [end] ──► [chan]           end:  1 (rx)

2. after tx.send(Msg { inbox: rx })
   tx ──► [chan] buffer: [Msg ─┐]    chan: 2 (tx, end)
   rx ──► [end] ◄──────────────┘     end:  2 (rx, the buffered Msg)
           └──► [chan]

3. leak() returns: tx and rx let go
          [chan] buffer: [Msg ─┐]    chan: 1 (end)
          [end] ◄──────────────┘     end:  1 (the buffered Msg)
           └──► [chan]
```

The channel and its end hold each other, so neither count reaches zero. Since milestone 243 a channel lets go of what it buffers once its last receiver goes, which frees a channel holding its own *sender*; here the buffer holds the receiver, so the last receiver never goes.

The cycle collector (milestone 240) frees groups that hold only each other, but only `Ref` boxes inside one task: it stops at shared objects, and a channel and its end are shared.

### Why the collector can't just walk shared objects while tasks run

Shared objects never change in place (copy-on-write writes in place only with one holder, and a `Ref` never crosses tasks), and a channel's buffer can be read under its lock. But references to shared objects are still copied and dropped by running tasks, and trial deletion reads each count at a different moment:

```
M holds tx; M sits in channel C's buffer; task T also holds a copy of M.

collector                              task T (on another worker)
---------                              ------
reads C's count: 2 (held by M, end)
                                       let t = m.tx;   // copies tx: C's count 3
                                       drops m         // M is still buffered
reads M's count: 1 (held by the buffer)
subtracts holds from inside the group:
   C: 2 − 2 = 0, M: 1 − 1 = 0
→ frees C and M                         T still holds t: a use after free
```

So a collection over shared objects needs a moment when no Lugha code runs anywhere. (Bacon and Rajan's concurrent cycle collector solves this with extra validation passes; it is far more machinery than the problem warrants here.)

Only channels need it: every other shared value is built once and never changed in place, so it can only point at older objects and can't be part of a cycle. Actors let go of their state when they end (milestone 243), and a `Task` can't be stored, so their handles can't leak in a cycle either.

### Ways to fix it

1. **Collect when every worker is idle (recommended).** Channels whose element type can reach a `Receiver` are registered as cycle-prone when made (a compile-time fact, like a `Ref` cell's). When the scheduler finds every worker parked (where it already decides whether to report a deadlock), and at exit under `LUGHA_RC_REPORT`, it runs trial deletion over the registered channels, their receiving ends and what they buffer, the walk stopping at actor handles. Nothing else runs then, so the counts are consistent. Cost: none while the program runs; a program that never pauses keeps its leaked channels until it does. Most programs pause whenever every task waits on the network or a timer.
   - C threads: a `direct` callback runs Lugha code on a thread C made. The collection must not overlap one: callbacks in flight are counted, and a callback entering during a collection waits for it to end (short). `realtime` callbacks change no object counts (they hold their captures through their record's counter) and need not wait.
2. **Stop the world at safe points.** The collector sets a flag; every worker stops at its next preemption point (a function's entry or a loop's head); it collects; they go on. It can run at any time, but every worker and every C thread in a callback must reach a safe point, and all tasks pause for the collection.
3. **Leave it, documented.** The pattern is avoidable: send a `Sender` for replies, never the channel's own `Receiver`.

### Tests a fix needs

- The leak above in a loop, under `LUGHA_RC_POISON=1 LUGHA_RC_REPORT=1`: `0 live` (in `tests/programs/concurrency/channels/`, which `tests/leaks.rs` runs).
- Two channels each buffering the other's receiver.
- A channel whose buffered receiver is also held by a running task: not freed, and still usable.
- With option 1: a program that never goes idle keeps the cycle until exit, where the report's collection frees it.
- `tests/scheduler_stress.rs` with ThreadSanitizer: collections racing direct callbacks from a thread C made.

---

## Two writers on one ring hang on Windows instead of panicking

**Status:** open, found 2026-11-28 on CI's Windows runners (x64 and ARM64).

### What happens

`tests/rings.rs`'s `two_writers_at_once_panic` starts four C threads that each call `try_send` on one `Ring` through a `direct` callback. On Linux and macOS the first time two meet, the ring's one-writer check panics and the program ends within a quarter of a second. On Windows the program never ends: the test runs out its ten minutes. It is ignored on Windows.

### Why

Not yet known. Either the check never fires (the threads never meet inside `try_send`, which would take far more than 200 million calls), or it fires and the panic, raised on a thread C made rather than a worker, doesn't end the process: the exit path waiting on something those threads or the workers hold.

### Ways to fix it

1. **Find which, first:** run the case on a Windows runner with `LUGHA_WORKERS=1` and a count of calls made printed from C, and with a debugger's thread dump once it hangs.
2. If the panic doesn't end the process: end it from the panicking thread as an unhandled exception would (`TerminateProcess` after the message), as the runtime does for a Windows exception it can't recover from.

### Tests a fix needs

- `two_writers_at_once_panic` passing on Windows, no longer ignored.

---

## ARM64 Windows prints the smallest subnormal `f64` wrongly

**Status:** open, found 2026-11-28 on CI's ARM64 Windows runner. A C library bug, not ours.

### What happens

A Windows ARM64 build prints `5.0e-324` (the smallest subnormal `f64`) as `3.3621031431120935e-4932`, a `long double`'s smallest normal, and reads it back as a different number. x64 Windows, Linux and macOS print it right. `tests/json.rs` swaps the wrong text for the right one on ARM64 Windows only.

### Why

Not confirmed. The number is formatted by the C library zig links for `aarch64-windows-gnu`, and the wrong value is exactly a `long double`'s smallest normal, so its `long double` path most likely mishandles subnormals there.

### Ways to fix it

1. **Print floats with our own shortest-digits algorithm** (Ryū or similar) in the runtime, as Rust and Go do, so no C library's `printf` is on the path. Exact everywhere; larger change.
2. **Wait for zig's MinGW** to fix it, and drop the swap in `tests/json.rs` then.

### Tests a fix needs

- `tests/json.rs`'s round trip on ARM64 Windows without the swap.

---

## A closure passed as a C callback inside a generic function is refused

**Status:** open, found 2026-11-29 by lugha-gtk's port to v18 (its PRP-002), on lughac 0.18.24.

### What happens

```
extern fun keep(cb: direct fun(i64, data), user: data, free: release);

fun later<M: Sendable>(k: i64, msg: M) {
    keep(fun(n: i64) {             // error[E0475]: a `direct` callback, which may run on a
        let x = k + n;             // thread C made, can't be a function value whose
    });                            // captures are unknown
}

fun main() {}
```

Any closure literal passed to a C callback with `data` (`direct` or `spawned`) inside a generic function is E0475, whatever it captures: an `i64`, a `Sender<M>` with `M: Sendable`, nothing of `M` at all. The same closure in a plain function is accepted, and a generic function's `s.spawn(fun() { … }())` capturing an `M: Sendable` is accepted too. lugha-gtk's `Button.on_click<M: Sendable>(inbox, msg)` couldn't be written directly.

### Why

`static_callbacks` (`src/check/callbacks.rs`) judges a callback argument by its entry in `fun_origins`: a named function passes, a closure's recorded captures are each checked with `must_send`, and no entry means "a function value whose captures are unknown", judged by its type, a `fun(…)`, which is never sendable. `closure_origin` (`src/check/fun_interfaces.rs`) records a closure only "outside generic code" (`self.type_params.is_empty()`), since an origin names an instance for `Own` function types. So inside a generic function a closure literal has no entry and falls to the unknown case.

### Ways to fix it

1. **Judge a closure literal by its captures directly** in `static_callbacks` when it has no origin: for an argument that is `ExprKind::Closure`, take `self.captures` and each local's type, as `closure_origin` does, and `must_send` each. A capture typed `M` with `M: Sendable` already passes `must_send`, as it does for `spawn`. `fun_origins` stays as it is for `Own` types.
2. Record origins in generic code too, without the instance label: wider, since `own_input` and `types.rs` read them.

The workaround lugha-gtk uses: build the callback in a plain function that captures a `Sendable` interface value (its `Posting`), made by the generic one.

### Tests a fix needs

- `tests/programs/c/callbacks/`: inside a generic function with `M: Sendable`, a closure capturing an `i64`, a `Sender<M>` and an `M` passed as a `direct` and a `spawned` callback, accepted; one capturing a `Ref` still E0475, and one capturing an unbounded `T` E0475 naming `T`.
