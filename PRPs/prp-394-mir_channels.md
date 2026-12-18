## FEATURE: `--via=mir` compiles channels and `select`: `Chan<T>.new(n)`, `Chan<T>.unbounded()`, `Ring<T>.new(n)`, `send`, `try_send`, `recv`, `try_recv`, `close`, `for x of rx`, `is`, and `select` with receiving and sending arms, `after` and `default`.

This becomes milestone 378.

## OBJECTIVE
`--via=mir` builds 368 suite programs. The commonest gap left is "a value of type channel" (53 programs). The next are actors (25), the system's calls and stdin, `Weak` (5) and shields (4).

```lugha
import std.task;

fun produce(tx: Sender<i64>, n: i64) {
    for i in 0..n {
        tx.send(i * i);
    }
    tx.close();
}

fun main(console: Console) {
    let r = scope s {
        let (tx, rx) = Chan<i64>.new(2);
        s.spawn(produce(tx, 5));
        let mut sum = 0;
        for x of rx {
            sum += x;
        }
        sum
    };
    console.println(r.debug());
    let (a, b) = Chan<string>.new(1);
    select {
        got = b.recv() => console.println("got {got.debug()}"),
        after(5) => console.println("nothing yet"),
    }
    a.send("hi");
    select {
        got = b.recv() => console.println("got {got.debug()}"),
        default => console.println("empty"),
    }
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir chan.la
Ok(30)
nothing yet
got Some("hi")
rc: … 0 live
```

**Measured before writing:** with channel types and these operations taken off the gap list, 41 more programs have no gap left, so about 409. The 12 other channel programs also need actors (most of them), the system's calls, or a debug form of a task.

## CONTEXT
- **Read first:**
  - `src/mir/ops.rs`: `ChanNew`, `ChanUnbounded`, `RingNew`, `Send`, `TrySend`, `Recv`, `TryRecv`, `Close`, `Select`, `Received`;
  - `src/mir/lower_channels.rs` (`for x of rx`, `select`) and `lower_tasks.rs` (`handle_method`);
  - the interpreter's `interp_chans.rs`: every operand is borrowed, and the runtime keeps its own count of what it holds (a value sent, a value a failed `try_send` gives back);
  - codegen's `channels.rs` and `select.rs`, which this reuses.
- **Changes:**
  - `src/codegen/from_mir/`: a new `channels.rs` (the operations and `select`), `tasks.rs` (dispatch to it), `gaps.rs`, `types.rs` (`Ty::Sender`, `Ty::Receiver`), and `Rvalue::Same`;
  - codegen's `chan_new`, `chan_method` and `select` split where a half taking values is needed (the expression halves stay as they are);
  - the MIR: `TrySend` says whether the end is a ring's, and `Received` says which arm it reads (judgement call 2).
- **Spec:** no language change. The spec gets a §11 row 378, a "Changes" line, and the `--via` row.
- **Decisions:** decision 248's slices. No new decision is needed.

## REQUIREMENTS

### Must Do
- **Types:**
  - `Ty::Sender(T)` is codegen's channel pointer, and `Ty::Receiver(T)` its receiving end, counted as codegen counts them.
  - A ring's writing end has the same layout as a sender, so `Ty::Sender` covers it.
- **Making a channel:** `ChanNew`, `ChanUnbounded` and `RingNew` call `lugha_rt_chan_new`, `_unbounded` or `lugha_rt_ring_new` with the element's size, set up the channel's release of what it buffers, and make the receiving end, as `chan_new` does.
- **Operations:** the MIR's operands are borrowed, so compiled code retains what the channel keeps.
  - `Send` retains the value, marks it shared, and calls `lugha_rt_chan_send`.
  - `TrySend` does the same and calls `lugha_rt_chan_try_send`, or `lugha_rt_ring_try_send` on a ring. `Full` and `Closed` give back the value it holds.
  - `Recv` and `TryRecv` load the channel from the receiving end and call `lugha_rt_chan_recv` or `_try_recv`.
  - `Close` calls `lugha_rt_chan_close`.
- **`for x of rx`** needs nothing of its own: the MIR lowers it to `Recv` in a loop.
- **`is`:** `Rvalue::Same` compares two pointers, for channel ends and `Ref`s.
- **`select`:**
  - `Select` fills codegen's case table: each channel arm's channel, kind, and data slot, a send's value retained and marked.
  - It calls `lugha_rt_task_select` with the `after` milliseconds (`-1` without one) and whether there's a `default`, and releases each sending arm's value that wasn't sent.
  - `Received { arm }` reads that arm's case: `Some(value)` if it got one, else `None`.
- **Gaps stay gaps:** actors, the system's calls, stdin, `Weak`, resources, shields, `independent(f)` handlers, `pinned` scopes, and a receiver used as an `Iter`.
- **The sweep** builds, runs and compares as now, with its counting and copy checks, at `LUGHA_WORKERS=1`.

### Must NOT Do
- No change to codegen's output, the default build, the runtime, or anything a program prints. A split codegen helper keeps its IR byte for byte.
- No change to the MIR beyond judgement call 2. A difference between the two builds is a bug fixed under this PRP and listed in CHANGES DURING THE BUILD.
- No new crate, no `unsafe`, no new E-code, no new runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **Reuse codegen's channels and case table whole.** The runtime moves a value byte for byte in element layout, so the slot, size and release function must be codegen's. A MIR copy of them would be a second copy of an ABI with the runtime.
  2. **Two small MIR changes, which the interpreter ignores:**
     - `TrySend { ring }`: the MIR maps a ring's writing end to `Ty::Sender`, but a ring has its own `try_send` in the runtime, which never locks or allocates.
     - `Received { arm }`: compiled code needs to know which case to read. Today `Received` takes nothing, as the interpreter keeps the arm that ran. The `select` the arm belongs to keeps its table's address in one slot per function, so the arm reads it there. A nested `select` in the arm's body comes after the arm's `Received`, so it never overwrites it first.
  3. **`Same` in this slice:** it's `rx.is(other)` (2 programs gap on it) and a `Ref`'s `is`, a pointer comparison either way.
  4. **New code in its own file** (`from_mir/channels.rs`); `tasks.rs` dispatches the channel operations to it.
- **Security:** none. No `unsafe`, no dependency, no new input. The runtime's channels run as they do now.

## TESTS
- [x] `codegen/from_mir` unit tests (IR text):
  - `Chan<T>.new` calls `lugha_rt_chan_new` with the element's size, `lugha_rt_rc_chan_setup` and `lugha_rt_chan_end`;
  - `send` retains and marks its value before `lugha_rt_chan_send`;
  - a ring's `try_send` calls `lugha_rt_ring_try_send`;
  - `recv` loads the channel from the receiving end;
  - `select` calls `lugha_rt_task_select` with its case table, and an arm's `Received` reads its case's flag;
  - `rx.is(other)` compares pointers;
  - an actor is still a gap.
- [x] Integration tests (`tests/mir_build_counted.rs`), each at `-O0` and `-O2` with the default build's stdout, exit code and `0 live`:
  - the OBJECTIVE's program;
  - a `select` with a sending arm that loses, so its value is released, and one that wins;
  - `try_send` on a full channel and on a ring, `try_recv` on an empty and a closed one, and a send on a closed channel panicking.
- [x] Codegen's own unit tests for the split helpers pass unchanged; `--lib mir::` passes with the two MIR changes.
- [x] The sweep: every program it builds matches, uses no freed object, and is never worse than codegen's live count.

## ACCEPTANCE
- [x] The sweep builds about 409 programs (the count recorded here), at `-O0` and `-O2`, all matching, with no live count above codegen's.
- [x] `cargo test --lib codegen:: mir::`, `--test mir_build --test mir_build_counted --test mir --test comments --test emit_mir` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [x] The spec's §11 row 378, "Changes" line and `--via` row; CHANGELOG; TODO (channels off the list); `skill/SKILL.md`'s `milestone:`; decision 248's record of what's built.

## CHANGES DURING THE BUILD
- **Measured:** 411 programs build (the estimate was about 409), all matching at `-O0` and `-O2`. They allocate 5,923,615 objects against codegen's 5,932,096, and copy 24,391 shared arrays against codegen's 24,421.
- **Scope widened, with the user's okay: source places on the MIR's runtime calls.** A channel's panic (`send on a closed channel`, a second `close`, a negative capacity) and a deadlock report name where each operation was written; with no places, a MIR build said `1:1`. That was already so for scope ends, spawns and joins (PRP-393).
  - `Callee::Runtime(op, at)` now carries the source offset of what the call was written as. Compiled code passes it to the runtime as codegen does: a call's start, a `select`'s start, a `for x of rx`'s receiver, and a scope body's closing `}`. The interpreter and printer ignore it.
  - The sweep now compares a concurrency case's expected stderr (its panic or deadlock report, places included) with the MIR build's.
- **The other cases' stderr isn't compared yet:** the MIR's own panics (integer overflow, division by zero, an index out of bounds, `@caller_location`) report `1:1`, as its arithmetic and indexing carry no place, and a warning is printed by the build, not the program. Both are in TODO, with a wrong message found the same way: an `i32` index of `-1` prints as `4294967295` from the MIR (on main already).
- **Tests in their own file:** `tests/mir_build_counted.rs` is at 399 lines, so the channel programs are in `tests/mir_build_channels.rs`.
- **Codegen's splits:** `chan_new_with`, `select_call`, `fill_case` and `release_unsent` take values; `three_way` and the case table's helpers are shared. Codegen's IR is unchanged.

## NEXT, NOT IN THIS PRP
- Actors (25 programs), then shields and handlers, `Weak`, the system's calls and stdin, then extern C.
