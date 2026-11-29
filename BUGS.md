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

## A `select` used as a value gives out a freed value

**Status:** open, found 2026-11-29 by lugha-gtk's port to v18 (its PRP-002), on lughac 0.18.24.

### What happens

```
fun main(console: Console) {
    let (tx, rx) = Chan<string>.unbounded();
    let n = 7;
    let _ = tx.try_send("got {n}");
    let got: Option<string> = select {
        m = rx.recv() => m,
        default => None,
    };
    console.println(got.debug());      // Some("\"\\\"), then:
}                                      // panic: use of freed memory (reference counting)
```

Any counted value a `select` yields as an expression is already freed: the received value, a string or array built in the arm (`"x{n}"`, `[n, n]`, `"{m.unwrap()}"`) whether or not it uses the received value, from a `recv`, `default` or `after` arm alike, and from a function whose body is the `select`. It prints garbage and then panics, or panics at once. Numbers come through (`Chan<i64>`, `Some(7)`), and so does a value used inside the arm or assigned to an outer `let mut` from it (`m = rx.recv() => { got = m; }`). No C is involved.

### Why

`select_arms` (`src/codegen/select.rs`) stores each arm's value into its `select.value` slot with a plain `build_store`. The arm's fresh value is a statement temporary (and the received value is put in a statement slot, `rc_statement_slot`), so it is let go of when the arm ends, and the slot holds a pointer to freed memory. `match` (`matching.rs`) and `if` (`control.rs`) do this through the counting helpers instead: a result slot (`rc_result_slot`), each branch's value moved or retained into it (`rc_branch_value`), statement bounds per arm (`rc_statement_start`/`rc_statement_end`), and `rc_result_ready` after the merge.

### Ways to fix it

1. **Do what `match` does** (likely the whole fix): for a counted result type, make `select.value` a result slot, wrap each arm in `rc_statement_start`/`rc_statement_end`, store with `rc_branch_value(&arm.body, v, (result, &rty))`, and call `rc_result_ready(expr.id, result)` at `select.end`. Check the received binding's statement slot still lets go of an `Option` the arm doesn't return, and that `rc_unsent`'s handling of unsent `send` values is unchanged.

### Tests a fix needs

- `tests/programs/concurrency/`: a `select` yielding a received `string`, an `Option<string>`, an enum carrying a string, a string and an array built in a `recv`, a `default` and an `after` arm, and one returned from a function; each printed correctly, and `LUGHA_RC_REPORT=1` showing nothing live at exit (the received value not returned is still freed).
- The same on four workers (`tests/workers.rs`'s sweep covers the program suite).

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

---

## A collected cycle holding a used channel and its receiving end frees the channel's buffer twice

**Status:** open, found 2026-11-29 by kivuli's port to v18 (its PRP-074, DECISION-052), on lughac 0.18.24.

### What happens

```
struct Hooks {
    reactions: Ref<Map<i64, fun()>>,
    events: Sender<i64>,
    queue: Receiver<i64>,
}

@test
fun sent_never_called() {
    let (events, queue) = Chan<i64>.unbounded();
    let h = Hooks { reactions: Ref.new(Map<i64, fun()> {}), events: events, queue: queue };
    // A closure capturing `h`, kept inside `h`: a cycle through the `Ref`.
    h.reactions.update(fun(rs) {
        let mut more = rs;
        more[0] = fun() {
            let _ = h.reactions.get().len;
        };
        more
    });
    let _ = h.events.try_send(0);
}
```

`lughac test` reports `FAILED` with `free(): double free detected in tcache 2` (glibc aborts) once the test ends and the cycle collector frees the cycle. The same test passes without the `try_send`, or with the `Receiver` left out of the struct (the cycle then holds only the sender); reading the value back (`try_recv`) doesn't help. As a program nothing crashes: the cycle is never collected before exit. kivuli keeps one such cycle per app (reactions capturing the hooks that hold them and their event queue), so every test that drops one aborts.

### Why

`cc_free_dead` (`runtime/memory/cycles.c`) visits each dead object once with `RC_RELEASE`, every one already marked `RC_COLLECTING` so the releases between them do nothing, then frees their blocks. Here the dead objects include the channel and its receiving end, and both visits free the channel's ring buffer:

- `rc_chan_visit` (`runtime/channels/chans.c`) releases the buffered values and calls `free(c->buf)`, but leaves `c->buf`, `c->len` and `c->head` as they were;
- `rc_recv_visit` calls `chan_unread(end->chan)`, which takes `c->buf` and `c->len`, sets them to `NULL` and `0`, releases the values and calls `free(buf)`.

When the end is visited first, `chan_unread` empties the channel and the channel's own visit frees `NULL`. When the channel is visited first, `chan_unread` frees the same buffer again (and releases the buffered values a second time). An unbounded channel has no buffer until its first send makes one (`grow`), and `free(NULL)` twice is harmless: which is why only a channel that was sent on crashes. The order is the collector's object order, so whether a program crashes can change with unrelated code.

### Ways to fix it

1. **Make the channel's release idempotent:** after `free(c->buf)` in `rc_chan_visit` (`RC_RELEASE`), set `c->buf = NULL`, `c->len = 0`, `c->head = 0`. Either order is then safe: `chan_unread` after it finds nothing to release or free. The smallest change; `ring_visit` (the real-time ring path) wants the same check.
2. **Let the receiving end skip the channel while it's being collected:** in `rc_recv_visit`, call `chan_unread` only when the channel's header isn't `RC_COLLECTING`; the channel's own visit releases what it buffered. Narrower, but it makes the end's visit depend on the collector's state.

1 is the fix; 2 is worth having only if `chan_unread`'s wake-ups (`UNREAD_OK` for waiting senders) must not run on a channel already being freed, which can't have waiters once it's dead.

### Tests a fix needs

- A program test beside `tests/programs/types/weak_refs/collected.la`: the test above passes, in both orders (the receiver declared before and after the sender in the struct), with a bounded channel (`Chan<i64>.new(4)`) as well as an unbounded one, and with a value still buffered; `LUGHA_RC_REPORT=1` shows the cycle freed and nothing live.
