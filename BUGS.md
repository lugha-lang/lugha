# BUGS — lugha

Known bugs that are understood but not fixed: what happens, why, and the ways to fix each one that have been weighed. When one is fixed, its entry moves to CHANGELOG.

---

## At -O2, `popover_depth`'s recursion overflows the stack in the default build

**Status:** open, found 2026-12-22, while comparing `--via=mir` builds with the default build. Default build at `-O2` only: at `-O0`, and from the MIR at either level, the program prints `600`.

### What happens

`tests/programs/runtime/slot_sharing/popover_depth.la` walks a 600-level tree, two recursive results built one after the other in one block:

```
$ lughac build -O2 popover_depth.la -o p && ./p
panic: stack overflow
```

It exits 101 after making 601 of its 1,203 objects. The suite runs its cases at `-O0`, so it never sees this.

### Why

`walk`'s frame on x86-64 Linux, read from each binary's prologue:

| build | `-O0` | `-O2` |
|---|---|---|
| default | 12.1 KB | 16.7 KB |
| `--via=mir` | (not read) | 10.1 KB |

600 frames of 16.7 KB are about 10 MB, past a task's 8 MiB stack; 12.1 KB fits. Why `-O2` makes the frame bigger than `-O0` isn't known yet: perhaps LLVM inlines into `walk` and the inlined bodies' `Big`/`T` temporaries no longer share slots, as codegen's own slot sharing does at `-O0`.

### Ways to fix it

Not yet weighed: first read the `-O2` IR of `walk` to see which slots grow, then compare with the MIR's build, whose frame is smaller at `-O2`.

### Tests a fix needs

`popover_depth` built at `-O2` printing `600`, in the default build and from the MIR.

---

## A panic in a shield's last expression skips its `defer`s and leaks

**Status:** open, found 2026-12-19, while compiling shields from the MIR. Codegen only: a `--via=mir` build runs the `defer`s and frees all.

### What happens

```
fun main(console: Console) {
    defer console.println("main: unwound");
    let n = shield within 1_000 {
        let xs: string[] = ["a" + "b"];
        defer console.println("shield: unwound");
        xs[3]
    };
    console.println(n);
}
```

It panics and exits 101, as it should, and prints `main: unwound`, but never `shield: unwound`; `LUGHA_RC_REPORT=1` finds 2 objects still alive (`xs` and its string). With the panic in a statement instead (`let k = xs[3]; k`), the `defer` runs and nothing leaks.

### Why

Not traced to the line yet. `codegen/shields.rs` gives the body's calls still without a pad, its last expression's, the shield's pad through `unwind_statement(start)` once the block is lowered. By then the block's own `defer`s and locals have left `self.defers` and the statement records, so the pad's cleanup (`scope_cleanup`, which runs the `defer`s above the shield's mark) finds none to run or release.

### Fixes weighed

- Lower a shield's last expression as a scope's body lowers its own, which runs the `defer`s on the same panic (`scope s { …; xs[3] }` prints them and frees all): it gets a pad while the block's `defer`s and locals are still known.
- Or keep the block's `defer`s and records until the pad is made. More invasive: the block's exits run them already.

## A panicking `independent(f)` handler leaks its `Failure`

**Status:** open, found 2026-12-16, while checking the MIR's handlers against compiled code.

### What happens

```
fun bad(n: i64): Result<i64, string> = Err("bad {n}");
fun main(console: Console) {
    let loud = scope s independent(fun(f: Failure) {
        panic("handler {f.task}");
    }) {
        s.spawn(bad(5));
        5
    };
    console.println(loud.is_err());
}
```

It prints `true` and exits 0, as it should: a handler's panic fails the scope. But `LUGHA_RC_REPORT=2` finds two objects still alive at exit, the error `"bad 5"` and the task's name, which the `Failure` handed to the handler holds.

### Why

The task's failure path (`codegen/scope_failures.rs`, `task_failure`) builds the `Failure`, calls the handler through `call_handler`, then releases the `Failure` after the policy's arms meet. `call_handler` calls the handler with a plain `call`, not an `invoke` with a cleanup. So a panic in the handler unwinds straight past the release.

### Ways to fix it

- Call the handler with an `invoke` whose cleanup releases the `Failure` and resumes unwinding, as calls with live counted temporaries do elsewhere.

### Tests a fix needs

- The program above under `LUGHA_RC_REPORT=1`: nothing live at exit.

---

## A shared library with an interface impl doesn't link with GNU ld

**Status:** open, found 2026-12-02 (lughac 0.18.30 and since), while testing scopes C opens.

### What happens

```
struct Oops { what: string }
impl Display for Oops { fun show(self): string = "oops: {self.what}"; }
extern fun say(w: string): string = Oops { what: w }.show();
```

`lughac build --shared lib.la -o libat.so` on Linux with the system `cc` (GNU ld) fails:

```
/usr/bin/x86_64-linux-gnu-ld.bfd: libat.so: version node not found for symbol lugha_fn_Oops.show@Display
/usr/bin/x86_64-linux-gnu-ld.bfd: failed to set dynamic section sizes: bad value
```

A program with the same impl links; so does a library without one.

### Why

An impl's method is named `lugha_fn_<Type>.<method>@<Interface>`. A shared library is linked with a version script (`src/link/shared.rs`) showing only the exports, and GNU ld reads a defined symbol's `@` as a symbol version, `name@VERSION`, whose node the script doesn't define. lld (the NDK's, zig's) doesn't object, so Android and cross builds weren't hit.

### Fixes weighed

- **Name impl methods without `@`** (another separator in the symbol prefix rules): correct everywhere, touches every impl's symbol and whatever reads those names (backtraces, the cycle collector's names, tests).
- **Keep `@` but hide the symbols before ld sees the script** (internal linkage for everything not exported): needs codegen to know which symbols are exports, which it does; but a name with `@` may trip other tools too.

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

## A panic in a deferred statement reruns the defers already run

**Status:** open, found 2026-12-14 (lughac 0.18.44 and since), while lowering `defer` in the MIR.

### What happens

```lugha
fun boom(console: Console, n: i64) {
    console.println(n);
    if n == 2 { panic("in defer"); }
}

fun main(console: Console) {
    defer boom(console, 1);
    defer boom(console, 2);
    defer boom(console, 3);
    console.println(0);
}
```
prints `0`, `3`, `2`, then panics. The unwind then prints `3` and `2` again, and the second panic ends the program. `boom(3)` runs twice and `boom(1)` never runs. A file closed in a defer would be closed twice. The spec says a panic runs every *pending* defer. A defer that has run, or is running, is no longer pending. So the run should be `0`, `3`, `2`, `1`, as Go and Zig do and as the MIR's interpreter does.

### Why

`run_defers` (`src/codegen/defer.rs`) lowers the pending statements inline at an exit and leaves them pending. That is right for code after the exit, which is dead. But each inline statement is lowered with `unwind_statement`, whose landing pad runs `run_defers(0)`: every defer still in the list, the running one and those already run included.

### Ways to fix it

1. **Pad each inline deferred statement with what was pending before it,** as the MIR does: while the k-th one is lowered, its calls' cleanup runs only the defers reached before it (an index into the flattened list, kept while `run_defers` lowers). The pad still releases the frame's values.
2. Pop each defer from the list before it is lowered and restore the list after the exit: simpler, but every other exit lowered meanwhile would see a list that is too short.

### Tests a fix needs

- The program above printing `0`, `3`, `2`, `1` and exiting 101, as a case in `tests/programs/control/defer/`.
- The same with the defers in nested blocks and with a `return` exit.

---

## `Rng.between` panics on a range wider than `i64.MAX`

**Status:** open, found 2026-12-15 (lughac 0.18.44 and since), while drawing random integers for a library.

### What happens

```lugha
import std.random;

fun main(console: Console) {
    let mut rng = random.seeded(1);
    console.println(rng.between(i64.MIN, i64.MAX));
}
```

panics with `integer overflow at <std>/random.la:85:28` and exits 101. Any range whose width `hi - lo` passes `i64.MAX` does the same, such as `between(-10, i64.MAX)`. The range isn't empty, so the method's doc promises a value: an `i64` in `lo..hi`, each equally likely.

### Why

`between` works out the width as `hi - lo` in `i64` and hands it to `below(n: i64)`. Every non-empty range's width fits in a `u64`, but not in an `i64` once the range holds more than half of all `i64`s, and Lugha's overflow check panics.

### Ways to fix it

1. **Take the width as a `u64`:** `hi.wrapping_sub(lo).truncate<u64>()` is the exact width of every non-empty range. Run `below`'s unbiased draw on that `u64` (a private helper both share), and give back `lo.wrapping_add(r.truncate<i64>())`. A probe of this, 20 000 draws over ranges that work today, gave the same values as the current `between` for the same seed, so seeded programs don't change. It also returned values across the whole of `i64.MIN..i64.MAX`.
2. Draw `next_u64().truncate<i64>()` until it lands in `lo..hi` when the width overflows: a range that wide holds over half of all `i64`s, so under two tries on average. This is simpler, but it takes a second path for wide ranges.

### Tests a fix needs

- The program above printing a value and exiting 0, as a case beside `std.random`'s others in `tests/programs/`.
- `between(-10, i64.MAX)` and `between(i64.MIN, 0)` staying in range, and a range that works today giving the same values as before for a fixed seed.
