## FEATURE: The experimental MIR lowers a scope's `within`, `until`, `limit` and `pinned`, `s.remaining()`, and `shield within ms { … }`.

This becomes milestone 357.

## OBJECTIVE
A scope's deadline stopped seven program cases, and a shield stopped four. `limit` and the rest of a scope's settings stopped one or two more. The interpreter already had a virtual clock for sleeps, so deadlines and shields can be exact on it.

This program shows the whole of it:

```lugha
import std.task;

fun nap(console: Console, n: i64) {
    task.sleep(n);
    console.println("nap {n}");
}

fun main(console: Console) {
    let r = scope s limit 2 {
        s.spawn(nap(console, 30));
        s.spawn(nap(console, 10));
        s.spawn(nap(console, 5));
        console.println("spawned all");
    };
    console.println(r.is_ok());
    let r = scope outer within 100 {
        let inner = scope s within 1_000 {
            console.println(s.remaining().unwrap() <= 100);
            task.sleep(500);
        };
        console.println("inner {inner.is_err()}");
    };
    match r {
        .Err(f) => console.println("{f.task} {f}"),
        .Ok(_) => console.println("?"),
    }
    let n = shield within 50 {
        task.sleep(20);
        3
    };
    console.println(n);
    let t = scope s within 40 {
        let r = shield within 10 {
            task.sleep(100);
            1
        };
        console.println("shield gave {r}");
        task.sleep(100);
        2
    };
    console.println(t.debug());
}
```

Compiled, on one worker, it prints this and exits with 0. The interpreter prints the same:

```
nap 10
spawned all
nap 5
nap 30
true
true
inner true
outer scope `outer` passed its deadline
3
Err(Failure { task: "s", kind: Deadline })
```

## CONTEXT
- **Spec §6, scope settings:**
  - `limit n`: `s.spawn` waits while `n` tasks run. `n` must be at least 1, or it panics as the scope starts.
  - `within ms` and `until t`: a deadline, never later than the enclosing scope's.
  - `pinned`: one worker thread.
  - `s.remaining()`: the milliseconds left, or `None`.
- **Spec §6, deadlines:** once a deadline passes, the scope's body and tasks are cancelled with `.Deadline`, and the scope fails with `.Deadline` unless something failed first.
- **Spec §6, shields:** `shield within ms` holds cancellation off for its block, at most `ms`. One entered while its task unwinds is cut off at its deadline, and the code after it runs.
- **Spec §9, Time and order:** a plain test's time is virtual. It moves only when every task waits, and then jumps to the earliest timer.
- **The runtime:** `runtime/tasks/scope_time.c` (deadlines and shields) and `codegen/shields.rs` (the shield's pad).
- **The parser** makes a shield the block `{ $os.shield_enter(ms); defer $os.shield_exit(); { body } }`.

## REQUIREMENTS
1. **Scope settings:** `scope s limit n within ms { … }` lowers to `rt.scope_enter<s limit within>(n, ms)`.
   - The values are evaluated in written order.
   - `until` is printed `until`.
   - `pinned` lowers to nothing: one thread runs everything here.
2. **`s.remaining()`** lowers to `rt.remaining(s)`.
3. **A shield** lowers to `rt.shield_enter(ms)` and the block, with `rt.shield_exit()` in its `defer`. A pad at the block's edge calls `rt.shield_caught()`:
   - on a cut-off, it gives the first unwind back, and the code after the shield runs. If the shield has a value, the run ends instead with the runtime's message.
   - any other unwind goes on past the shield.
   - `rt.shield_end()` comes after the shield, where a held cancellation applies.
   - Inside a `defer`'s unwind chain, the shield's body still gets unwind blocks.
4. **The interpreter's clock:** when no task is ready, it jumps to the earliest of:
   - a sleeper's wake;
   - a scope's deadline;
   - the end of a shield holding a waiting task's cancellation.

   Deadlines fire first, latest-started scope first, as the runtime's list keeps them. A body in two scopes whose deadlines pass together is cancelled by the inner one.
5. **`limit`:** `spawn` waits while the scope's limit is reached, and tries again once one of the scope's tasks ends.
6. **Out of scope:**
   - `independent(f)`: the handler must run inside the failing task, which is its own piece of work. One case.
   - Rings: one case.
   - Ctrl-C.

## DESIGN
- **`ops.rs`:**
  - `ScopeEnter` gains `limit: bool` and `deadline: Option<Deadline>`, where `Deadline` is `Within` or `Until`.
  - New ops `Remaining`, `ShieldEnter`, `ShieldExit`, `ShieldCaught` and `ShieldEnd`.
- **Lowering:**
  - `lower_tasks.rs`: the settings, `remaining`, and the parser's `$os.shield_*` calls.
  - New `lower_shields.rs`: the pad.
- **The interpreter:**
  - New `interp_time.rs`: `Shield` (a task's depth, until, in-unwind, and the interrupted unwind), `deadline`, `remaining`, `wait_for_room`, `shielded`, `cut_off`, `next_time`, `fire_times` and `shield_op`.
  - Scope records gain `limit`, `room`, `deadline` and `timed`.
  - `cancel` doesn't wake a shielded waiter.
  - `cancel_due` respects shields and cut-offs.
  - `unwind` sets the first unwind aside on a cut-off.

My calls, for review:
- **Virtual time moves only when every task waits,** as `lughac test` runs it. A task busy past its deadline is therefore never stopped here: `busy_body.la`, `within.la` and the busy shield in `shield_in_defer.la` count as too long to interpret, not as mismatches.
- **`until t` reads the interpreter's clock,** which starts at 0. Its results match a compiled program only when they don't depend on the real clock.
- **`pinned` is accepted and ignored,** since the interpreter has one thread.
- **A shield's cut-off with a value** ends the run with the runtime's message. This is lowered as a panic while unwinding, which the interpreter already ends the run on.

## TESTS
- **Unit** (`time_tests.rs`):
  - a limit under one panics;
  - printer pins for the settings and the shield's calls.
- **`tests/mir.rs`:**
  - the OBJECTIVE program, compared with compiled output;
  - `until` from 0 and a shield in a `defer` cut off: `Some(100)`, `Some(70)`, `cut off`, `after`.
- **The sweep:** every case that lowers still matches. The count goes up from 371.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- Every MIR file stays at or under 500 lines.

## CHANGES DURING THE BUILD
- **Deadlines fire latest-started first.** I first fired them in start order, which let the outer scope cancel a body that the inner scope's own deadline should have cancelled (`inner true` went missing). The runtime keeps its list newest first.
- **Results:** 378 of 498 cases lower, up from 371, and all 378 match. Three are now too long to interpret: the busy loops above. 155 MIR unit tests pass.
- **Program tests that sleep live in `tests/mir.rs`,** whose helper loads `std`. The unit helper doesn't.
